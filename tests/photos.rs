//! Photos through the API.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use axum::http::{Method, header};
use common::{Bench, passphrase, picture, stored_files, upload};
use serde_json::json;

#[tokio::test]
async fn photos_are_off_by_default() {
    let bench = Bench::populated();
    let anna = bench.token("anna").await;
    assert_eq!(bench.get("/v1/photos").await.code(), "feature_disabled");
    assert_eq!(upload(&bench, &anna, &picture(), "2026-12").await.code(), "feature_disabled");
}

#[tokio::test]
async fn photo_life_cycle() {
    let bench = Bench::populated_with(&[("PHOTOS_ENABLED", "true"), ("PHOTO_DELAY_HOURS", "0")]);
    let (anna, bob) = (bench.token("anna").await, bench.token("bob").await);
    let judge = bench.register("judge").await;
    let judge_id = judge["user"]["id"].as_str().unwrap().to_owned();
    bench.app.store(move |s| s.set_moderator(&judge_id, true)).await.unwrap();
    let judge = judge["accessToken"].as_str().unwrap().to_owned();

    assert_eq!(upload(&bench, &anna, b"<html>", "2026-12").await.code(), "unsupported_media");
    assert_eq!(upload(&bench, &anna, &picture(), "old").await.code(), "terms_required");
    let huge = vec![0; 6 << 20];
    assert_eq!(upload(&bench, &anna, &huge, "2026-12").await.code(), "payload_too_large");
    let photo = upload(&bench, &anna, &picture(), "2026-12").await.expect(201);
    let id = photo["id"].as_str().unwrap();
    let image = format!("/v1/photos/{id}/320.webp");

    // Pending: invisible to the public, visible to its author and moderators.
    assert_eq!(bench.get(&image).await.code(), "not_found");
    assert_eq!(bench.get("/v1/photos").await.expect(200)["items"], json!([]));
    let mine = bench.get_as(&anna, "/v1/me/photos").await.expect(200);
    assert_eq!(mine["items"][0]["status"], "pending");
    let queue_path = "/v1/moderation/photos";
    assert_eq!(bench.get_as(&bob, queue_path).await.code(), "forbidden");
    let queue = bench.get_as(&judge, queue_path).await.expect(200);
    let preview = queue["items"][0]["thumbUrl"].as_str().unwrap();
    assert_eq!(bench.get_as(&judge, preview).await.status, 200);
    assert_eq!(bench.get_as(&anna, preview).await.code(), "forbidden");

    let decision = format!("{queue_path}/{id}");
    let no_reason = json!({"decision": "reject"});
    assert_eq!(bench.post_as(&judge, &decision, no_reason).await.code(), "bad_request");
    let approve = json!({"decision": "approve",
        "blur": [{"x": 0.1, "y": 0.1, "width": 0.2, "height": 0.2}]});
    bench.post_as(&judge, &decision, approve.clone()).await.expect(200);
    assert_eq!(bench.post_as(&judge, &decision, approve).await.code(), "conflict");

    let answer = bench.get(&image).await;
    assert_eq!(answer.headers[header::CONTENT_TYPE], "image/webp");
    assert_eq!(&answer.body[8..12], b"WEBP");
    let list = bench.get("/v1/photos?routeId=tec:R1&vehicleModel=Citaro").await.expect(200);
    assert_eq!(list["items"][0]["credit"], "anna");
    assert!(list["items"][0].get("createdAt").is_none(), "only the month is public");

    // Someone reports it; the moderator removes it; the files are gone.
    let flag = json!({"reason": "privacy", "explanation": "My face", "goodFaith": true});
    let notice = bench.post(&format!("/v1/photos/{id}/flag"), flag).await.expect(201);
    let notice = notice["noticeId"].as_str().unwrap();
    let followed = format!("/v1/notices/{notice}");
    assert_eq!(bench.get(&followed).await.expect(200)["status"], "open");
    let open = bench.get_as(&judge, "/v1/moderation/notices").await.expect(200);
    assert_eq!(open["items"].as_array().unwrap().len(), 1);
    let remove = json!({"decision": "remove", "reason": "A person can be recognised"});
    bench.post_as(&judge, &format!("/v1/moderation/notices/{notice}"), remove).await.expect(200);
    assert_eq!(bench.get(&image).await.code(), "not_found");
    assert_eq!(stored_files(&bench), 0);
    let decided = bench.get(&followed).await.expect(200);
    assert_eq!((&decided["status"], &decided["decision"]), (&json!("decided"), &json!("remove")));
}

#[tokio::test]
async fn photos_can_be_deleted_by_their_author_only() {
    let bench = Bench::populated_with(&[("PHOTOS_ENABLED", "true")]);
    let (anna, bob) = (bench.token("anna").await, bench.token("bob").await);
    let photo = upload(&bench, &anna, &picture(), "2026-12").await.expect(201);
    let path = format!("/v1/photos/{}", photo["id"].as_str().unwrap());
    assert_eq!(bench.call(Method::DELETE, &path, Some(&bob), None).await.code(), "not_found");
    bench.call(Method::DELETE, &path, Some(&anna), None).await.expect(204);
    assert_eq!(stored_files(&bench), 0);
    // Deleting the account deletes the photos too.
    upload(&bench, &anna, &picture(), "2026-12").await.expect(201);
    let confirmation = json!({"currentPassword": passphrase("anna")});
    bench.call(Method::DELETE, "/v1/me", Some(&anna), Some(confirmation)).await.expect(204);
    assert_eq!(stored_files(&bench), 0);
}
