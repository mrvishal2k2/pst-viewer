use super::{router, AppState};
use crate::archives::ArchiveManager;
use crate::paths;
use axum::body::Body;
use axum::http::{header, HeaderMap, Request, StatusCode};
use http_body_util::BodyExt;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tower::ServiceExt;
use zip::ZipArchive;

fn samples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../samples")
}

fn bundled_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../backend/tests/fixtures/libyal-outlook.pst")
}

fn fixture_pst() -> PathBuf {
    let candidate = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../backend/tests/fixtures/libyal-outlook.pst");
    if candidate.exists() {
        candidate
    } else {
        bundled_fixture()
    }
}

fn app(name: &str) -> (axum::Router, PathBuf) {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("pst-viewer-test-{name}-{}-{seq}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    paths::set_data_dir_override(Some(dir.clone()));
    (router(AppState { manager: Arc::new(Mutex::new(ArchiveManager::new())) }), dir)
}

async fn request_with_headers(
    app: &axum::Router,
    method: &str,
    uri: &str,
    body: Option<&str>,
    extra_headers: &[(&str, &str)],
) -> (StatusCode, HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if body.is_some() {
        builder = builder.header("content-type", "application/json");
    }
    for (k, v) in extra_headers {
        builder = builder.header(*k, *v);
    }
    let response = app
        .clone()
        .oneshot(builder.body(Body::from(body.unwrap_or("").to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let bytes = response.into_body().collect().await.unwrap().to_bytes().to_vec();
    (status, headers, bytes)
}

async fn request(app: &axum::Router, method: &str, uri: &str, body: Option<&str>) -> (StatusCode, Vec<u8>, String) {
    let (status, headers, bytes) = request_with_headers(app, method, uri, body, &[]).await;
    let disposition = headers
        .get(header::CONTENT_DISPOSITION)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string();
    (status, bytes, disposition)
}

async fn json(app: &axum::Router, method: &str, uri: &str, body: Option<&str>) -> Value {
    let (status, bytes, _) = request(app, method, uri, body).await;
    assert!(status.is_success(), "{} {} -> {} {}", method, uri, status, String::from_utf8_lossy(&bytes));
    serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

async fn wait_indexed(app: &axum::Router, id: &str) -> Value {
    for _ in 0..400 {
        let status = json(app, "GET", &format!("/api/status?archive_id={id}"), None).await;
        if status["indexing"] == false {
            return status;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    panic!("indexing did not finish for {id}");
}

fn flatten_folders(nodes: &[Value]) -> HashMap<String, Value> {
    let mut flat = HashMap::new();
    let mut stack: Vec<Value> = nodes.to_vec();
    while let Some(node) = stack.pop() {
        if let Some(path) = node["path"].as_str() {
            flat.insert(path.to_string(), node.clone());
        }
        if let Some(children) = node["children"].as_array() {
            stack.extend(children.iter().cloned());
        }
    }
    flat
}

fn zip_entries(bytes: &[u8]) -> HashMap<String, Vec<u8>> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).expect("valid zip");
    let mut map = HashMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).expect("zip entry");
        let name = entry.name().expect("zip entry name").into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).expect("read zip entry");
        map.insert(name, data);
    }
    map
}

#[tokio::test]
async fn sample_archives_match_the_python_viewer() {
    let _guard = paths::test_override_lock().lock().await;
    let (app, dir) = app("samples");
    let root = samples_dir();
    let mut opened = Vec::new();
    for name in ["workplace-full.pst", "support-desk.pst", "offline-cache.ost", "feature-showcase.pst"] {
        let path = root.join(name);
        let body = serde_json::json!({"path": path}).to_string();
        let payload = json(&app, "POST", "/api/open", Some(&body)).await;
        let id = payload["archive_id"].as_str().unwrap().to_string();
        let status = wait_indexed(&app, &id).await;
        opened.push((name.to_string(), id, status));
    }

    let snapshot = json(&app, "GET", "/api/archives", None).await;
    assert_eq!(snapshot["archives"].as_array().unwrap().len(), 4);
    assert_eq!(snapshot["active_id"].as_str().unwrap(), opened[3].1);

    // 1) workplace-full.pst
    let wp_id = &opened[0].1;
    let workplace = &opened[0].2;
    assert_eq!(workplace["warnings"], 0);
    assert!(workplace["error"].is_null());
    assert_eq!(workplace["encryption"], "none");
    assert_eq!(workplace["password_protected"], false);
    assert_eq!(workplace["counts"]["all"], 15);
    assert_eq!(workplace["counts"]["mail"], 5);
    assert_eq!(workplace["counts"]["meeting"], 1);
    assert_eq!(workplace["counts"]["appointment"], 3);
    assert_eq!(workplace["counts"]["contact"], 2);
    assert_eq!(workplace["counts"]["task"], 2);
    assert_eq!(workplace["counts"]["note"], 2);
    assert_eq!(workplace["counts"]["other"], 0);
    assert_eq!(workplace["counts"]["unread"], 3);
    assert_eq!(workplace["counts"]["threads"], 4);

    let wp_threads = json(&app, "GET", &format!("/api/threads?archive_id={wp_id}"), None).await;
    assert_eq!(wp_threads["total"], 4);
    let readiness = wp_threads["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["subject"] == "Q4 Release Readiness")
        .expect("Q4 Release Readiness thread");
    assert_eq!(readiness["message_count"], 3);
    let readiness_detail = json(
        &app,
        "GET",
        &format!("/api/threads/{}?archive_id={wp_id}", urlencoding(readiness["key"].as_str().unwrap())),
        None,
    )
    .await;
    let readiness_msgs = readiness_detail["messages"].as_array().unwrap();
    assert_eq!(readiness_msgs.len(), 3);
    assert!(readiness_msgs.iter().any(|m| !m["quoted_html"].as_str().unwrap_or("").is_empty()));
    assert!(readiness_msgs.iter().any(|m| !m["cc"].as_array().unwrap().is_empty()));

    let wp_mails = json(&app, "GET", &format!("/api/messages?archive_id={wp_id}&kind=mail"), None).await;
    let wp_kit_summary = wp_mails["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["subject"] == "Q4 Product Update & Launch Kit")
        .expect("Q4 Product Update & Launch Kit");
    let wp_kit_id = wp_kit_summary["id"].as_str().unwrap();
    let wp_kit = json(&app, "GET", &format!("/api/messages/{wp_kit_id}?archive_id={wp_id}"), None).await;
    assert!(wp_kit["body_html"].as_str().unwrap().contains("/attachments/a0/content"));
    let wp_att_names: Vec<&str> = wp_kit["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        wp_att_names,
        vec![
            "brand-badge.png",
            "roadmap-chart.png",
            "q4-brief.pdf",
            "launch-metrics.csv",
            "release-config.json",
        ]
    );
    for (aid, prefix, must_be_inline) in [
        ("a1", b"\x89PNG".as_slice(), true),
        ("a2", b"%PDF".as_slice(), true),
        ("a3", b"mail-index".as_slice(), true),
        ("a4", b"{".as_slice(), true),
    ] {
        let (st, bytes, disp) = request(&app, "GET", &format!("/api/messages/{wp_kit_id}/attachments/{aid}/content?archive_id={wp_id}"), None).await;
        assert_eq!(st, StatusCode::OK);
        if must_be_inline {
            assert!(disp.starts_with("inline;"), "{aid} disp={disp}");
        }
        if aid == "a3" || aid == "a4" {
            let text = String::from_utf8_lossy(&bytes);
            let needle = if aid == "a3" { "mail-index" } else { "calendar-recurrence" };
            assert!(text.contains(needle), "{aid} missing {needle}");
        } else {
            assert!(bytes.starts_with(prefix), "{aid} prefix mismatch");
        }
    }

    let wp_appts = json(&app, "GET", &format!("/api/messages?archive_id={wp_id}&kind=appointment"), None).await;
    let wp_appt_items = wp_appts["items"].as_array().unwrap();
    assert_eq!(wp_appt_items.len(), 3);
    assert!(wp_appt_items.iter().any(|a| a["is_all_day"] == true));
    let standup = wp_appt_items.iter().find(|a| a["subject"] == "Platform Standup").expect("Platform Standup");
    assert_eq!(standup["recurrence"]["kind"], "weekly");
    assert_eq!(standup["recurrence"]["weekdays"], serde_json::json!([1, 3]));

    let wp_contacts = json(&app, "GET", &format!("/api/messages?archive_id={wp_id}&kind=contact"), None).await;
    let wp_contact_items = wp_contacts["items"].as_array().unwrap();
    assert_eq!(wp_contact_items.len(), 2);
    assert!(wp_contact_items[0]["contact_email"].as_str().unwrap().ends_with("@example.test"));

    let wp_tasks = json(&app, "GET", &format!("/api/messages?archive_id={wp_id}&kind=task"), None).await;
    let wp_task_items = wp_tasks["items"].as_array().unwrap();
    assert_eq!(wp_task_items.len(), 2);
    let wp_statuses: HashSet<_> = wp_task_items.iter().filter_map(|t| t["task_status"].as_str()).collect();
    assert_eq!(wp_statuses, HashSet::from(["In progress", "Complete"]));

    let wp_notes = json(&app, "GET", &format!("/api/messages?archive_id={wp_id}&kind=note"), None).await;
    assert_eq!(wp_notes["items"].as_array().unwrap().len(), 2);

    // 2) support-desk.pst
    let support = &opened[1].2;
    assert_eq!(support["warnings"], 0);
    assert!(support["error"].is_null());
    assert_eq!(support["counts"]["mail"], 7);
    assert_eq!(support["counts"]["threads"], 4);
    assert_eq!(support["counts"]["unread"], 3);

    // 3) offline-cache.ost
    let ost = &opened[2].2;
    assert_eq!(ost["warnings"], 0);
    assert!(ost["error"].is_null());
    assert_eq!(ost["encryption"], "compressible");
    assert_eq!(ost["password_protected"], true);
    assert_eq!(ost["counts"]["mail"], 3);
    assert_eq!(ost["counts"]["appointment"], 1);
    assert_eq!(ost["counts"]["note"], 1);

    // 4) feature-showcase.pst
    let showcase = &opened[3].2;
    assert_eq!(showcase["encryption"], "compressible");
    assert_eq!(showcase["password_protected"], false);
    assert_eq!(showcase["warnings"], 0);
    assert!(showcase["error"].is_null());
    assert_eq!(showcase["counts"]["mail"], 20);
    assert_eq!(showcase["counts"]["meeting"], 3);
    assert_eq!(showcase["counts"]["appointment"], 6);
    assert_eq!(showcase["counts"]["contact"], 4);
    assert_eq!(showcase["counts"]["task"], 5);
    assert_eq!(showcase["counts"]["note"], 3);
    assert_eq!(showcase["counts"]["other"], 0);
    assert_eq!(showcase["counts"]["all"], 41);
    assert_eq!(showcase["counts"]["unread"], 7);
    assert_eq!(showcase["counts"]["threads"], 17);

    let id = &opened[3].1;
    // Folder hierarchy
    let folders_json = json(&app, "GET", &format!("/api/folders?archive_id={id}"), None).await;
    let folders = flatten_folders(folders_json.as_array().unwrap());
    assert_eq!(folders["Top of Personal Folders/Empty Folder"]["message_count"], 0);
    assert_eq!(folders["Top of Personal Folders/Archive/2025"]["message_count"], 1);
    assert_eq!(folders["Top of Personal Folders/Projects/2026 Rollout/Engineering"]["message_count"], 2);

    // Conversations
    let threads = json(&app, "GET", &format!("/api/threads?archive_id={id}&limit=100"), None).await;
    assert_eq!(threads["total"], 17);
    assert_eq!(threads["message_total"], 23);
    let migration = threads["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["subject"] == "Zero-Downtime Migration Plan — Approved")
        .expect("migration thread");
    assert_eq!(migration["message_count"], 4);
    assert_eq!(migration["unread_count"], 2);
    assert_eq!(migration["important"], true);
    assert_eq!(migration["has_attachments"], true);
    let detail = json(
        &app,
        "GET",
        &format!("/api/threads/{}?archive_id={id}", urlencoding(migration["key"].as_str().unwrap())),
        None,
    )
    .await;
    let mig_msgs = detail["messages"].as_array().unwrap();
    assert_eq!(mig_msgs.len(), 4);
    let mig_folders: HashSet<_> = mig_msgs.iter().filter_map(|m| m["folder_path"].as_str()).collect();
    assert_eq!(
        mig_folders,
        HashSet::from([
            "Top of Personal Folders/Inbox",
            "Top of Personal Folders/Sent Items",
            "Top of Personal Folders/Projects/2026 Rollout/Engineering",
        ])
    );
    assert!(mig_msgs.iter().filter(|m| !m["quoted_html"].as_str().unwrap_or("").is_empty()).count() >= 2);
    assert!(mig_msgs[0]["headers"].as_str().unwrap().contains("X-Mailer: ExampleMail 4.2"));

    let budget = threads["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["subject"] == "Annual Budget Forecast 2026")
        .expect("budget thread");
    assert_eq!(budget["message_count"], 3);

    let meeting_thread = threads["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["subject"] == "Q4 Architecture Sign-Off")
        .expect("meeting thread");
    assert_eq!(meeting_thread["message_count"], 2);
    let meeting_detail = json(
        &app,
        "GET",
        &format!("/api/threads/{}?archive_id={id}", urlencoding(meeting_thread["key"].as_str().unwrap())),
        None,
    )
    .await;
    let meeting_classes: HashSet<_> = meeting_detail["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|m| m["message_class"].as_str())
        .collect();
    assert_eq!(
        meeting_classes,
        HashSet::from(["IPM.Schedule.Meeting.Request", "IPM.Schedule.Meeting.Resp.Pos"])
    );

    // Mail messages & body variants
    let messages = json(&app, "GET", &format!("/api/messages?archive_id={id}&kind=mail,meeting&limit=100"), None).await;
    let by_subject = |subject: &str| {
        messages["items"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["subject"] == subject)
            .unwrap_or_else(|| panic!("missing {subject}"))
            .clone()
    };
    assert_eq!(by_subject("Legacy Sync Bridge Check")["message_class"], "IPM.Schedule.Meeting.Canceled");

    let kit_id = by_subject("Executive Dashboard & Media Kit")["id"].as_str().unwrap().to_string();
    let kit = json(&app, "GET", &format!("/api/messages/{kit_id}?archive_id={id}"), None).await;
    let kit_html = kit["body_html"].as_str().unwrap();
    assert!(kit_html.contains("/attachments/a0/content"));
    assert!(!kit_html.contains("<script"));
    assert!(!kit_html.contains("<style"));
    assert!(!kit_html.contains("window.__stripped"));
    for (att_id, prefix) in [
        ("a1", b"\x89PNG".as_slice()),
        ("a2", b"%PDF".as_slice()),
        ("a3", b"service,".as_slice()),
        ("a4", b"{".as_slice()),
    ] {
        let (st, bytes, disp) = request(&app, "GET", &format!("/api/messages/{kit_id}/attachments/{att_id}/content?archive_id={id}"), None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(disp.starts_with("inline;"), "{att_id}: {disp}");
        assert!(bytes.starts_with(prefix), "{att_id} prefix mismatch");
    }

    // Remote image blocking
    let remote_id = by_subject("Weekly Engineering Digest (Remote Images Blocked)")["id"].as_str().unwrap().to_string();
    let remote_msg = json(&app, "GET", &format!("/api/messages/{remote_id}?archive_id={id}"), None).await;
    let remote_html = remote_msg["body_html"].as_str().unwrap();
    assert_eq!(remote_html.matches("data-remote-src=").count(), 2);
    assert!(!remote_html.to_ascii_lowercase().contains(" src="));

    // Office attachment previews + Save all ZIP
    let office_id = by_subject("Office Attachment Preview Pack (DOCX, XLSX, PPTX)")["id"].as_str().unwrap().to_string();
    let docx_prev = json(&app, "GET", &format!("/api/messages/{office_id}/attachments/a0/preview?archive_id={id}"), None).await;
    assert!(docx_prev["text"].as_str().unwrap().contains("PST Viewer Onboarding Guide"));
    assert!(docx_prev["text"].as_str().unwrap().contains("Section 1\tOpening Archives"));

    let xlsx_prev = json(&app, "GET", &format!("/api/messages/{office_id}/attachments/a1/preview?archive_id={id}"), None).await;
    let xlsx_text = xlsx_prev["text"].as_str().unwrap();
    assert!(xlsx_text.contains("— Sheet 1 —"));
    assert!(xlsx_text.contains("— Sheet 2 —"));
    assert!(xlsx_text.contains("us-east"));

    let pptx_prev = json(&app, "GET", &format!("/api/messages/{office_id}/attachments/a2/preview?archive_id={id}"), None).await;
    let pptx_text = pptx_prev["text"].as_str().unwrap();
    for slide_label in ["Slide 1", "Slide 2", "Slide 3"] {
        assert!(pptx_text.contains(slide_label));
    }

    let (st, zip_bytes, _) = request(&app, "GET", &format!("/api/messages/{office_id}/attachments.zip?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    let entries = zip_entries(&zip_bytes);
    let entry_names: HashSet<&str> = entries.keys().map(String::as_str).collect();
    assert_eq!(
        entry_names,
        HashSet::from(["onboarding-guide.docx", "regional-metrics.xlsx", "product-roadmap.pptx"])
    );

    // Security download-only attachments + Unicode filename
    let sec_id = by_subject("Security Policy: SVG, ZIP, EML & Unicode Attachments")["id"].as_str().unwrap().to_string();
    for att_id in ["a0", "a1", "a2"] {
        let (st, _, disp) = request(&app, "GET", &format!("/api/messages/{sec_id}/attachments/{att_id}/content?archive_id={id}"), None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(disp.starts_with("attachment;"), "{att_id}: {disp}");
    }
    let (st, _, uni_disp) = request(&app, "GET", &format!("/api/messages/{sec_id}/attachments/a3/content?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(uni_disp.contains("filename*=UTF-8''Q4%20R%C3%A9sum%C3%A9"), "uni_disp={uni_disp}");

    // Multi-block >10KB attachment
    let diag_id = by_subject("Full Diagnostic Trace Bundle (Largest Message)")["id"].as_str().unwrap().to_string();
    let (st, diag_bytes, _) = request(&app, "GET", &format!("/api/messages/{diag_id}/attachments/a0/content?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(diag_bytes.len() > 10_000);
    assert!(diag_bytes.ends_with(b"status=OK\n"));

    // RTF-only, plain-text-only, attachment-only, 6 To / 4 Cc
    let rtf_id = by_subject("Legacy Client Memo (RTF-Only Body)")["id"].as_str().unwrap().to_string();
    let rtf_msg = json(&app, "GET", &format!("/api/messages/{rtf_id}?archive_id={id}"), None).await;
    assert_eq!(rtf_msg["body_kind"], "rtf");
    assert!(rtf_msg["body_text"].as_str().unwrap().contains("Legacy RTF memo with bold, italic, café accent"));

    let plain_id = by_subject("Incident Postmortem Notes (Plain-Text)")["id"].as_str().unwrap().to_string();
    let plain_msg = json(&app, "GET", &format!("/api/messages/{plain_id}?archive_id={id}"), None).await;
    assert_eq!(plain_msg["body_kind"], "text");
    assert_eq!(plain_msg["body_html"], "");
    assert!(plain_msg["body_text"].as_str().unwrap().contains("Root cause confirmed"));
    assert!(plain_msg["quoted_text"].as_str().unwrap().contains("On-Call SRE"));

    let empty_id = by_subject("Scanned Receipt (Attachment Only)")["id"].as_str().unwrap().to_string();
    let empty_msg = json(&app, "GET", &format!("/api/messages/{empty_id}?archive_id={id}"), None).await;
    assert_eq!(empty_msg["body_kind"], "empty");
    assert_eq!(empty_msg["body_text"], "");
    assert_eq!(empty_msg["attachment_count"], 1);

    let allhands_id = by_subject("Company All-Hands: 2026 Year-End Milestones")["id"].as_str().unwrap().to_string();
    let allhands_msg = json(&app, "GET", &format!("/api/messages/{allhands_id}?archive_id={id}"), None).await;
    assert_eq!(allhands_msg["to"].as_array().unwrap().len(), 6);
    assert_eq!(allhands_msg["cc"].as_array().unwrap().len(), 4);

    // Search, filters, sorting
    let oldest = json(&app, "GET", &format!("/api/threads?archive_id={id}&sort=oldest"), None).await;
    assert_eq!(oldest["items"][0]["subject"], "2025 Quarterly Audit Sign-Off");

    let largest = json(&app, "GET", &format!("/api/threads?archive_id={id}&sort=largest"), None).await;
    assert_eq!(largest["items"][0]["subject"], "Full Diagnostic Trace Bundle (Largest Message)");

    let phrase = json(
        &app,
        "GET",
        &format!("/api/threads?archive_id={id}&query={}", urlencoding("\"zero-downtime migration\"")),
        None,
    )
    .await;
    let phrase_subjects: Vec<&str> = phrase["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["subject"].as_str().unwrap())
        .collect();
    assert_eq!(
        phrase_subjects,
        vec![
            "Zero-Downtime Migration Plan — Approved",
            "Spring Infrastructure Review",
        ]
    );

    let unread_res = json(&app, "GET", &format!("/api/threads?archive_id={id}&unread=true"), None).await;
    assert_eq!(unread_res["message_total"], 7);

    let att_res = json(&app, "GET", &format!("/api/threads?archive_id={id}&has_attachments=true"), None).await;
    assert_eq!(att_res["total"], 6);
    assert!(att_res["items"].as_array().unwrap().iter().all(|t| t["has_attachments"] == true));

    let date_2025 = json(
        &app,
        "GET",
        &format!("/api/threads?archive_id={id}&date_from=2025-01-01&date_to=2025-12-31"),
        None,
    )
    .await;
    let date_2025_subjects: Vec<&str> = date_2025["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["subject"].as_str().unwrap())
        .collect();
    assert_eq!(date_2025_subjects, vec!["2025 Quarterly Audit Sign-Off"]);

    // Calendar, Contacts, Tasks, Notes
    let appointments = json(&app, "GET", &format!("/api/messages?archive_id={id}&kind=appointment&limit=20"), None).await;
    let appt_items = appointments["items"].as_array().unwrap();
    assert_eq!(appointments["total"], 6);
    assert!(appt_items.iter().any(|a| a["is_all_day"] == true));
    let kinds: HashSet<_> = appt_items.iter().filter_map(|item| item["recurrence"]["kind"].as_str()).collect();
    assert_eq!(kinds, ["weekly", "weekdays", "daily", "yearly"].into_iter().collect());

    let contacts = json(&app, "GET", &format!("/api/messages?archive_id={id}&kind=contact&limit=20"), None).await;
    let contact_items = contacts["items"].as_array().unwrap();
    assert_eq!(contact_items.len(), 4);
    assert!(contact_items
        .iter()
        .any(|c| c["contact_name"] == "External Press Desk" && c["contact_email"].as_str().unwrap_or("").is_empty()));

    let tasks = json(&app, "GET", &format!("/api/messages?archive_id={id}&kind=task&limit=20"), None).await;
    let task_items = tasks["items"].as_array().unwrap();
    assert_eq!(task_items.len(), 5);
    let statuses: HashSet<_> = task_items.iter().filter_map(|item| item["task_status"].as_str()).collect();
    assert_eq!(statuses, ["Not started", "In progress", "Waiting on someone", "Deferred", "Complete"].into_iter().collect());
    assert!(task_items.iter().any(|t| t["is_recurring"] == true));
    assert!(task_items.iter().any(|t| t["end_at"].is_null()));
    assert!(task_items.iter().any(|t| t["is_complete"] == true && !t["completed_at"].is_null()));

    let notes = json(&app, "GET", &format!("/api/messages?archive_id={id}&kind=note&limit=20"), None).await;
    assert_eq!(notes["items"].as_array().unwrap().len(), 3);

    // Transport headers boundary on non-transport items
    let draft_id = by_subject("Draft: Q1 2027 Hiring Plan")["id"].as_str().unwrap().to_string();
    for non_transport_id in [
        draft_id.as_str(),
        appt_items[0]["id"].as_str().unwrap(),
        contact_items[0]["id"].as_str().unwrap(),
        task_items[0]["id"].as_str().unwrap(),
        notes["items"][0]["id"].as_str().unwrap(),
    ] {
        let item_detail = json(&app, "GET", &format!("/api/messages/{non_transport_id}?archive_id={id}"), None).await;
        assert_eq!(item_detail["headers"], "", "unexpected headers on {non_transport_id}");
    }
    assert!(!kit["headers"].as_str().unwrap().is_empty());

    // Exports: EML (inline CID), multilingual PDF, thread PDF, CSV, EML ZIP, MBOX, ICS, VCF
    let (st, eml_bytes, _) = request(&app, "GET", &format!("/api/messages/{kit_id}/eml?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    let eml_str = String::from_utf8_lossy(&eml_bytes);
    assert!(eml_str.contains("multipart/related"), "EML missing multipart/related");
    assert!(eml_str.contains("Content-ID:"), "EML missing Content-ID");

    let uni_subject = "Global Release Notes — Résumé / Ελληνικά / Москва / नमस्ते / العربية / 中文";
    let uni_msg = by_subject(uni_subject);
    let uni_id = uni_msg["id"].as_str().unwrap();
    let (st, uni_pdf_bytes, _) = request(&app, "GET", &format!("/api/messages/{uni_id}/pdf?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(uni_pdf_bytes.starts_with(b"%PDF-"));
    assert!(uni_pdf_bytes.len() > 1_000_000, "multilingual PDF should embed Noto fonts");

    let (st, thread_pdf_bytes, _) = request(
        &app,
        "GET",
        &format!("/api/threads/{}/pdf?archive_id={id}", urlencoding(migration["key"].as_str().unwrap())),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(thread_pdf_bytes.starts_with(b"%PDF-"));

    let (st, csv_bytes, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=csv"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(csv_bytes.starts_with(b"\xEF\xBB\xBF"));
    let csv_text = String::from_utf8(csv_bytes).unwrap();
    assert_eq!(csv_text.lines().count(), 24); // header + 23 mail/meeting items

    let (st, eml_zip_bytes, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=eml-zip"), None).await;
    assert_eq!(st, StatusCode::OK);
    let eml_zip = zip_entries(&eml_zip_bytes);
    assert_eq!(eml_zip.len(), 23);
    assert!(eml_zip.keys().any(|name| name.starts_with("Top of Personal Folders/Projects/2026 Rollout/Engineering/")));

    let (st, mbox_bytes, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=mbox"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(mbox_bytes.starts_with(b"From "));

    let (st, ics_bytes, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=ics"), None).await;
    assert_eq!(st, StatusCode::OK);
    let ics_text = String::from_utf8(ics_bytes).unwrap();
    for marker in ["BEGIN:VCALENDAR", "VALUE=DATE", "FREQ=DAILY", "FREQ=WEEKLY", "FREQ=YEARLY"] {
        assert!(ics_text.contains(marker), "ICS missing {marker}");
    }

    let (st, vcf_bytes, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=vcf"), None).await;
    assert_eq!(st, StatusCode::OK);
    let vcf_text = String::from_utf8(vcf_bytes).unwrap();
    assert_eq!(vcf_text.matches("BEGIN:VCARD").count(), 4);

    // Export error statuses
    let (st, _, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=pdf&limit=1"), None).await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);
    let (st, _, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=bogus"), None).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn libyal_fixture_and_integration_parity() {
    let _guard = paths::test_override_lock().lock().await;
    let fixture = fixture_pst();
    assert!(fixture.is_file(), "missing fixture {}", fixture.display());

    let (app, dir) = app("fixture");
    let body = serde_json::json!({"path": fixture}).to_string();
    let opened = json(&app, "POST", "/api/open", Some(&body)).await;
    let id = opened["archive_id"].as_str().unwrap().to_string();
    let status = wait_indexed(&app, &id).await;

    assert_eq!(status["open"], true);
    assert!(status["error"].is_null());
    assert_eq!(status["warnings"], 0);
    assert_eq!(status["indexed"], 2);
    assert_eq!(status["total"], 2);
    assert_eq!(status["counts"]["all"], 2);
    assert_eq!(status["counts"]["mail"], 2);
    assert_eq!(status["counts"]["threads"], 1);

    // Folder tree & consistency invariants
    let folders_json = json(&app, "GET", &format!("/api/folders?archive_id={id}"), None).await;
    let folders = flatten_folders(folders_json.as_array().unwrap());
    let inbox = &folders["Top of Personal Folders/Inbox"];
    assert_eq!(inbox["message_count"], 1);
    assert_eq!(inbox["kind_counts"], serde_json::json!({"mail": 1}));
    assert_eq!(folders["Top of Personal Folders/Recovered_Group2"]["message_count"], 1);
    for folder in folders.values() {
        let mc = folder["message_count"].as_u64().unwrap();
        let uc = folder["unread_count"].as_u64().unwrap();
        let kc: u64 = folder["kind_counts"]
            .as_object()
            .unwrap()
            .values()
            .filter_map(|v| v.as_u64())
            .sum();
        assert!(mc >= kc);
        assert!(uc <= mc);
    }

    // Folder subtree filter
    let inbox_id = inbox["id"].as_str().unwrap();
    let inbox_msgs = json(&app, "GET", &format!("/api/messages?archive_id={id}&folder_id={inbox_id}"), None).await;
    assert_eq!(inbox_msgs["total"], 1);

    // Messages & thread sharing conv:fcee07c012bddf21
    let msgs = json(&app, "GET", &format!("/api/messages?archive_id={id}"), None).await;
    let items = msgs["items"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    for item in items {
        assert_eq!(item["subject"], "Welcome to Microsoft Office Outlook 2003");
        assert_eq!(item["sender_email"], "olteam@microsoft.com");
        assert_eq!(item["attachment_count"].as_u64().unwrap() + item["inline_attachment_count"].as_u64().unwrap(), 11);
    }

    let thread = json(&app, "GET", &format!("/api/threads/conv:fcee07c012bddf21?archive_id={id}"), None).await;
    assert_eq!(thread["messages"].as_array().unwrap().len(), 2);
    let first_msg_id = items[0]["id"].as_str().unwrap();

    // Detail HTML sanitization & remote image blocking
    let detail = json(&app, "GET", &format!("/api/messages/{first_msg_id}?archive_id={id}"), None).await;
    assert_eq!(detail["body_kind"], "html");
    assert!(detail["body_text"].as_str().unwrap().contains("Outlook"));
    let combined_html = format!("{}{}", detail["body_html"].as_str().unwrap(), detail["quoted_html"].as_str().unwrap());
    assert!(!combined_html.to_ascii_lowercase().contains("<script"));
    assert!(!combined_html.to_ascii_lowercase().contains("javascript:"));

    // /api/search
    let search = json(&app, "GET", &format!("/api/search?archive_id={id}&q=outlook"), None).await;
    assert_eq!(search["total"], 1);
    assert_eq!(search["message_total"], 2);

    // Attachment content, raw (no Cache-Control), preview (415), zip
    let (st, headers, jpeg) = request_with_headers(
        &app,
        "GET",
        &format!("/api/messages/{first_msg_id}/attachments/a0/content?archive_id={id}"),
        None,
        &[],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(jpeg.starts_with(b"\xFF\xD8"));
    assert_eq!(headers.get(header::CACHE_CONTROL).unwrap(), "private, max-age=600");

    let (st, headers, raw_jpeg) = request_with_headers(
        &app,
        "GET",
        &format!("/api/messages/{first_msg_id}/attachments/a0/raw?archive_id={id}"),
        None,
        &[],
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(raw_jpeg, jpeg);
    assert!(headers.get(header::CACHE_CONTROL).is_none());
    assert!(headers.get(header::CONTENT_DISPOSITION).unwrap().to_str().unwrap().starts_with("attachment;"));

    let (st, _, _) = request(&app, "GET", &format!("/api/messages/{first_msg_id}/attachments/a0/preview?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let (st, azip, _) = request(&app, "GET", &format!("/api/messages/{first_msg_id}/attachments.zip?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(zip_entries(&azip).len(), 11);

    // EML, PDF, batch exports with limit=1
    let (st, eml, _) = request(&app, "GET", &format!("/api/messages/{first_msg_id}/eml?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(String::from_utf8_lossy(&eml).contains("Welcome to Microsoft Office Outlook 2003"));

    let (st, mpdf, _) = request(&app, "GET", &format!("/api/messages/{first_msg_id}/pdf?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(mpdf.starts_with(b"%PDF-"));

    let (st, tpdf, _) = request(&app, "GET", &format!("/api/threads/conv:fcee07c012bddf21/pdf?archive_id={id}"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(tpdf.starts_with(b"%PDF-"));

    let (st, csv_limited, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=csv&limit=1"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(String::from_utf8(csv_limited).unwrap().lines().count(), 2);

    let (st, zip_limited, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=eml-zip&limit=1"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(zip_entries(&zip_limited).len(), 1);

    let (st, mbox_limited, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=mbox&limit=1"), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(mbox_limited.starts_with(b"From "));

    let (st, _, _) = request(&app, "GET", &format!("/api/export?archive_id={id}&format=pdf&limit=1"), None).await;
    assert_eq!(st, StatusCode::PAYLOAD_TOO_LARGE);

    // Invalid date filters rejected with 422
    for bad_uri in [
        format!("/api/threads?archive_id={id}&date_from=not-a-date"),
        format!("/api/messages?archive_id={id}&date_to=2026-13-99"),
    ] {
        let (st, _, _) = request(&app, "GET", &bad_uri, None).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_uri}");
    }

    // Second open uses the index cache (cached: true)
    let (st, _, _) = request(&app, "DELETE", &format!("/api/archives/{id}"), None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let reopened = json(&app, "POST", "/api/open", Some(&body)).await;
    let id2 = reopened["archive_id"].as_str().unwrap().to_string();
    let status2 = wait_indexed(&app, &id2).await;
    assert_eq!(status2["cached"], true);
    assert_eq!(status2["counts"], status["counts"]);

    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn http_api_security_and_lifecycle_parity() {
    let _guard = paths::test_override_lock().lock().await;
    let (app, dir) = app("security-lifecycle");
    let fixture = fixture_pst();

    // Security middleware checks (including IPv6 ::1 and case-insensitive localhost)
    for hdrs in [
        vec![("Origin", "http://[::1]:8000"), ("Host", "[::1]:8000")],
        vec![("Origin", "http://localhost:5173"), ("Host", "LOCALHOST:8000")],
        vec![("Sec-Fetch-Site", "same-origin"), ("Host", "127.0.0.1:8000")],
    ] {
        let (st, headers, _) = request_with_headers(&app, "GET", "/api/health", None, &hdrs).await;
        assert_eq!(st, StatusCode::OK, "expected 200 for {hdrs:?}");
        assert!(headers.get("content-security-policy").is_some());
        assert_eq!(headers.get("x-content-type-options").unwrap(), "nosniff");
    }
    for hdrs in [
        vec![("Origin", "https://evil.example")],
        vec![("Host", "rebind.evil.example:8000")],
        vec![("Sec-Fetch-Site", "cross-site")],
    ] {
        let (st, _, _) = request_with_headers(&app, "GET", "/api/health", None, &hdrs).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "expected 403 for {hdrs:?}");
    }

    // Session lifecycle: invalid open preserves active archive, delete closes cleanly
    let good_body = serde_json::json!({"path": fixture}).to_string();
    let good = json(&app, "POST", "/api/open", Some(&good_body)).await;
    let good_id = good["archive_id"].as_str().unwrap().to_string();
    wait_indexed(&app, &good_id).await;

    let broken = dir.join("broken.pst");
    std::fs::write(&broken, b"not a PST").unwrap();
    let bad_body = serde_json::json!({"path": broken}).to_string();
    let (st, bad_bytes, _) = request(&app, "POST", "/api/open", Some(&bad_body)).await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let bad_json: Value = serde_json::from_slice(&bad_bytes).unwrap();
    assert_eq!(bad_json["detail"]["code"], "invalid_format");

    let snap = json(&app, "GET", "/api/archives", None).await;
    assert_eq!(snap["active_id"], good_id);

    let (st, _, _) = request(&app, "DELETE", &format!("/api/archives/{good_id}"), None).await;
    assert_eq!(st, StatusCode::NO_CONTENT);
    let (st, _, _) = request(&app, "GET", &format!("/api/messages?archive_id={good_id}"), None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let _ = std::fs::remove_dir_all(&dir);
}

fn urlencoding(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            let ch = byte as char;
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.') {
                ch.to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}
