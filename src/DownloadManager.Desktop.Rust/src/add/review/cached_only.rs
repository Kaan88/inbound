use super::*;

const CACHED_MAGNET: &str =
    "magnet:?xt=urn:btih:1111111111111111111111111111111111111111&dn=CachedFilm.mkv";
const UNCACHED_MAGNET: &str =
    "magnet:?xt=urn:btih:2222222222222222222222222222222222222222&dn=UncachedIso.iso";
const UNKNOWN_MAGNET: &str =
    "magnet:?xt=urn:btih:3333333333333333333333333333333333333333&dn=UnknownArchive.zip";
const WEB_A: &str = "https://files.test/video-a.mp4";
const WEB_B: &str = "https://files.test/video-b.mp4";
const HOSTER: &str = "https://hoster.test/file/package.rar";
const ROUTES: &[&str] = &["torrents", "remoteOrdinaryWeb"];

fn reviewed_batch(
    input: &str,
    capabilities: &[&str],
    torrents_enabled: bool,
    replies: &[Value],
) -> Add {
    let mut a = Add::default();
    a.set_route_capabilities(&json!({"capabilities": capabilities}));
    a.update_settings(&json!({"revision": 1, "torrentsEnabled": torrents_enabled}));
    a.set_provider_configured(true);
    a.set_links(input);
    a.action("add.review.open");
    for (i, reply) in replies.iter().enumerate() {
        let action = if i == 0 {
            "add.review.check"
        } else {
            "add.next"
        };
        assert_eq!(a.action(action).unwrap().0, "remote.classify");
        a.reply("remote.classifyResult", reply);
    }
    a.action("add.review.done");
    a
}

fn cached_magnet_reply() -> Value {
    json!({
        "ok": true,
        "kind": "magnet",
        "provider": "torbox",
        "providerName": "TorBox",
        "cached": true,
        "files": [{"fileId": "17", "relativePath": "CachedFilm.mkv", "size": 1024, "selectable": true}]
    })
}

fn uncached_magnet_reply() -> Value {
    json!({
        "ok": true,
        "kind": "magnet",
        "provider": "torbox",
        "providerName": "TorBox",
        "cached": false
    })
}

fn unknown_magnet_reply() -> Value {
    json!({
        "ok": true,
        "kind": "magnet",
        "provider": "torbox",
        "providerName": "TorBox"
    })
}

fn ordinary_reply() -> Value {
    json!({
        "ok": true,
        "kind": "ordinaryLink",
        "checkIncomplete": false,
        "webProvider":"torbox","webAccountRevision": "rev-1"
    })
}

fn set_route(a: &mut Add, row: usize, choice: &str) {
    assert!(a.action(&format!("add.route.{row}")).is_none());
    assert!(a.action(choice).is_none());
}

#[test]
fn cached_only_routes_mixed_batch_and_never_approves_uncached() {
    let input = format!("{CACHED_MAGNET}\n{UNCACHED_MAGNET}\n{UNKNOWN_MAGNET}\n{WEB_A}");
    let mut a = reviewed_batch(
        &input,
        ROUTES,
        true,
        &[
            cached_magnet_reply(),
            uncached_magnet_reply(),
            unknown_magnet_reply(),
            ordinary_reply(),
        ],
    );
    // Switch the ordinary web link to TorBoxWeb first so cached-only must move it back to This PC.
    set_route(&mut a, 3, "add.choice.1");
    assert!(a.rows[3].via == Route::TorBoxWeb);

    let before = a.cached_only_batch().unwrap();
    assert_eq!(before.cached, 1);
    assert_eq!(before.eligible, 4);
    assert_eq!(before.torbox, 4);
    assert_eq!(before.local, 0);
    assert!(!before.applied);

    assert!(a.action("add.cachedOnly").is_none());
    let after = a.cached_only_batch().unwrap();
    assert!(after.applied);
    assert_eq!(after.torbox, 1);
    assert_eq!(after.local, 3);
    assert!(a.rows[0].via == Route::Torrent && a.rows[0].only_if_cached);
    assert!(a.rows[1].via == Route::LocalMagnet && !a.rows[1].only_if_cached);
    assert!(a.rows[2].via == Route::LocalMagnet && !a.rows[2].only_if_cached);
    assert!(a.rows[3].via == Route::Direct && !a.rows[3].only_if_cached);

    // Submit the whole batch and check every wire request.
    let (kind, body) = a.action("add.start").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(body["input"], CACHED_MAGNET);
    assert_eq!(body["approveUncached"], false);
    assert_eq!(body["selection"], "chosen");
    assert_eq!(body["fileIds"], json!(["17"]));
    a.reply("remote.addResult", &json!({"ok": true}));

    let (kind, body) = a.action("add.next").unwrap();
    assert_eq!(kind, "torrent.add");
    assert_eq!(body["input"], UNCACHED_MAGNET);
    assert_eq!(body["files"], "askWhenReady");
    a.reply("torrent.addResult", &json!({"ok": true}));

    let (kind, body) = a.action("add.next").unwrap();
    assert_eq!(kind, "torrent.add");
    assert_eq!(body["input"], UNKNOWN_MAGNET);
    a.reply("torrent.addResult", &json!({"ok": true}));

    let (kind, body) = a.action("add.next").unwrap();
    assert_eq!(kind, "job.add");
    assert_eq!(body["url"], WEB_A);
    a.reply("job.addResult", &json!({"accepted": true}));
    assert!(a.complete());
}

#[test]
fn no_made_up_web_cache_and_non_mixed_or_unreviewed_batches_are_ineligible() {
    // Unreviewed batch cannot use cached-only.
    let mut unreviewed = Add::default();
    unreviewed.set_route_capabilities(&json!({"capabilities": ROUTES}));
    unreviewed.update_settings(&json!({"revision": 1, "torrentsEnabled": true}));
    unreviewed.set_provider_configured(true);
    unreviewed.set_links(&format!("{CACHED_MAGNET}\n{WEB_A}"));
    assert!(unreviewed.cached_only_batch().is_none());
    assert!(unreviewed.action("add.cachedOnly").is_none());

    // Ordinary web links never produce a cached result even if a reply contains a bogus cached flag.
    let mut bogus_web = reviewed_batch(
        &format!("{WEB_A}\n{WEB_B}"),
        ROUTES,
        true,
        &[
            json!({"ok": true, "kind": "ordinaryLink", "cached": true, "webProvider":"torbox","webAccountRevision": "r"}),
            ordinary_reply(),
        ],
    );
    assert_eq!(bogus_web.rows[0].cached, None);
    assert!(bogus_web.cached_only_batch().is_none());
    set_route(&mut bogus_web, 0, "add.choice.1");
    assert!(bogus_web.action("add.cachedOnly").is_none());
    assert!(bogus_web.rows[0].via == Route::TorBoxWeb);

    // Zero cached items (uncached magnet + ordinary link): ineligible.
    let no_cached = reviewed_batch(
        &format!("{UNCACHED_MAGNET}\n{WEB_A}"),
        ROUTES,
        true,
        &[uncached_magnet_reply(), ordinary_reply()],
    );
    assert!(no_cached.cached_only_batch().is_none());

    // All cached magnets (not mixed): ineligible.
    let all_cached = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{UNCACHED_MAGNET}"),
        ROUTES,
        true,
        &[cached_magnet_reply(), cached_magnet_reply()],
    );
    assert!(all_cached.cached_only_batch().is_none());
}

#[test]
fn unroutable_uncached_provider_rows_block_cached_only_until_unchecked() {
    // Without local torrents capability, an uncached magnet cannot move to This PC.
    let mut no_local_cap = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{UNCACHED_MAGNET}"),
        &["remoteOrdinaryWeb"],
        true,
        &[cached_magnet_reply(), uncached_magnet_reply()],
    );
    assert!(no_local_cap.cached_only_batch().is_none());
    assert!(no_local_cap.action("add.cachedOnly").is_none());
    assert!(no_local_cap.rows[1].via == Route::Torrent);

    // With torrentsEnabled == false, an uncached magnet cannot move to This PC either.
    let mut disabled = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{UNCACHED_MAGNET}"),
        ROUTES,
        false,
        &[cached_magnet_reply(), uncached_magnet_reply()],
    );
    assert!(disabled.cached_only_batch().is_none());
    assert!(disabled.action("add.cachedOnly").is_none());

    // Selected hoster row blocks cached-only; unchecking the hoster makes the remaining mixed pair eligible.
    let mut with_hoster = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{WEB_A}\n{HOSTER}"),
        ROUTES,
        true,
        &[
            cached_magnet_reply(),
            ordinary_reply(),
            json!({"ok": true, "kind": "hosterLink", "cached": true}),
        ],
    );
    assert_eq!(with_hoster.rows[2].cached, None);
    assert!(with_hoster.cached_only_batch().is_none());
    with_hoster.action("add.row.2"); // Uncheck hoster.
    assert!(!with_hoster.rows[2].selected);
    assert!(with_hoster.cached_only_batch().is_some());
    set_route(&mut with_hoster, 1, "add.choice.1");
    with_hoster.action("add.cachedOnly");
    assert!(with_hoster.rows[0].only_if_cached);
    assert!(with_hoster.rows[1].via == Route::Direct);
    assert!(!with_hoster.rows[2].selected);

    // Selected local .torrent file cannot move to This PC and is never treated as cached.
    let with_torrent_file = reviewed_batch(
        &format!("{CACHED_MAGNET}\nC:\\data\\example.torrent\n{WEB_A}"),
        ROUTES,
        true,
        &[
            cached_magnet_reply(),
            json!({
                "ok": true,
                "kind": "torrentFile",
                "cached": true,
                "files": [{"fileId": "1", "relativePath": "a.bin", "size": 10, "selectable": true}]
            }),
            ordinary_reply(),
        ],
    );
    assert_eq!(with_torrent_file.rows[1].cached, None);
    assert!(with_torrent_file.cached_only_batch().is_none());
}

#[test]
fn per_row_manual_override_and_reapply_preserve_choices() {
    let mut a = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{UNCACHED_MAGNET}\n{WEB_A}"),
        ROUTES,
        true,
        &[
            cached_magnet_reply(),
            uncached_magnet_reply(),
            ordinary_reply(),
        ],
    );
    a.action("add.cachedOnly");
    assert!(a.cached_only_batch().unwrap().applied);

    // Manually override the uncached magnet back to TorBox and the ordinary web link to TorBox.
    set_route(&mut a, 1, "add.choice.1");
    set_route(&mut a, 2, "add.choice.1");
    assert!(!a.cached_only_batch().unwrap().applied);

    // Manually override the cached magnet to This PC, then re-apply cached-only.
    set_route(&mut a, 0, "add.choice.0");
    assert!(a.rows[0].via == Route::LocalMagnet && !a.rows[0].only_if_cached);
    a.action("add.cachedOnly");
    assert!(a.rows[0].via == Route::Torrent && a.rows[0].only_if_cached);
    assert!(a.rows[1].via == Route::LocalMagnet);
    assert!(a.rows[2].via == Route::Direct);

    // Override ONLY the ordinary web link to TorBox and submit:
    // cached magnet keeps approveUncached: false, manual TorBoxWeb gets approveUncached: true.
    set_route(&mut a, 2, "add.choice.1");
    let (kind, first) = a.action("add.start").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(first["approveUncached"], false);
    a.reply("remote.addResult", &json!({"ok": true}));

    let (kind, second) = a.action("add.next").unwrap();
    assert_eq!(kind, "torrent.add");
    assert_eq!(second["input"], UNCACHED_MAGNET);
    a.reply("torrent.addResult", &json!({"ok": true}));

    let (kind, third) = a.action("add.next").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(third["input"], WEB_A);
    assert_eq!(third["webProvider"], "torbox");
    assert_eq!(third["approveUncached"], true);
}

#[test]
fn duplicate_selection_is_preserved_and_unskipped_duplicate_reopens_action() {
    let mut a = Add::default();
    a.set_route_capabilities(&json!({"capabilities": ROUTES}));
    a.update_settings(&json!({"revision": 1, "torrentsEnabled": true}));
    a.set_provider_configured(true);
    a.update_jobs(&[json!({"id": "dup", "state": "completed", "url": WEB_A})]);
    a.set_links(&format!(
        "{CACHED_MAGNET}\n{UNCACHED_MAGNET}\n{WEB_A}\n{WEB_B}"
    ));
    // WEB_A (index 2) is a skipped duplicate; allow_duplicate is false.
    assert!(a.rows[2].duplicate && !a.rows[2].selected && !a.rows[2].allow_duplicate);

    a.action("add.review.open");
    for (i, reply) in [
        cached_magnet_reply(),
        uncached_magnet_reply(),
        ordinary_reply(),
    ]
    .into_iter()
    .enumerate()
    {
        let action = if i == 0 {
            "add.review.check"
        } else {
            "add.next"
        };
        assert_eq!(a.action(action).unwrap().0, "remote.classify");
        a.reply("remote.classifyResult", &reply);
    }
    a.action("add.review.done");

    // Skipped duplicate WEB_A was never classified (still Plain) and is unselected; batch is still eligible!
    assert!(a.cached_only_batch().is_some());
    a.action("add.cachedOnly");
    assert!(a.rows[2].duplicate && !a.rows[2].selected && !a.rows[2].allow_duplicate);
    assert!(a.rows[0].via == Route::Torrent && a.rows[0].only_if_cached);
    assert!(a.rows[1].via == Route::LocalMagnet);
    assert!(a.rows[3].via == Route::Direct);

    // Explicitly allow duplicate WEB_A, classify it, switch it to TorBox, then re-apply cached-only.
    a.action("add.row.2");
    assert!(a.rows[2].selected && a.rows[2].allow_duplicate);
    // Needs classification again until the newly selected duplicate is checked.
    assert!(a.cached_only_batch().is_none());
    a.action("add.review.open");
    assert_eq!(a.action("add.review.check").unwrap().0, "remote.classify");
    a.reply("remote.classifyResult", &ordinary_reply());
    a.action("add.review.done");
    set_route(&mut a, 2, "add.choice.1");
    assert!(!a.cached_only_batch().unwrap().applied);
    a.action("add.cachedOnly");
    assert!(a.rows[2].selected && a.rows[2].allow_duplicate && a.rows[2].via == Route::Direct);
}

#[test]
fn retry_downgrade_never_upgrades_cached_only_to_approve_uncached() {
    let mut a = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{UNCACHED_MAGNET}"),
        ROUTES,
        true,
        &[cached_magnet_reply(), uncached_magnet_reply()],
    );
    a.action("add.cachedOnly");
    assert!(a.rows[0].only_if_cached);

    // Retry row 0 and get cached: false (cache evicted between check and submit).
    a.action("add.review.open");
    a.show_link(0);
    assert_eq!(a.action("add.review.retry").unwrap().0, "remote.classify");
    a.reply("remote.classifyResult", &uncached_magnet_reply());
    a.action("add.review.done");
    assert_eq!(a.rows[0].cached, Some(false));
    assert!(a.rows[0].only_if_cached);
    assert!(a.cached_only_batch().is_none());

    let (kind, body) = a.action("add.start").unwrap();
    assert_eq!(kind, "remote.add");
    assert_eq!(body["approveUncached"], false);
}

#[test]
fn managed_auth_provider_change_and_panel_guards_block_cached_only() {
    // Managed guard.
    let mut managed = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{WEB_A}"),
        ROUTES,
        true,
        &[cached_magnet_reply(), ordinary_reply()],
    );
    managed.set_managed("Office NAS");
    assert!(managed.cached_only_batch().is_none());
    assert!(managed.action("add.cachedOnly").is_none());

    // Auth guard.
    let mut auth = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{WEB_A}"),
        ROUTES,
        true,
        &[cached_magnet_reply(), ordinary_reply()],
    );
    auth.auth = true;
    assert!(auth.cached_only_batch().is_none());
    assert!(auth.action("add.cachedOnly").is_none());

    // Account replacement discards the observation, never the restriction.
    let mut replaced = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{WEB_A}"),
        ROUTES,
        true,
        &[cached_magnet_reply(), ordinary_reply()],
    );
    replaced.action("add.cachedOnly");
    assert!(replaced.rows[0].only_if_cached);
    replaced.provider_account_event(true);
    assert_eq!(replaced.rows[0].cached, None);
    assert!(replaced.rows[0].only_if_cached);
    assert!(replaced.cached_only_batch().is_none());

    // Panel::Links allows cached-only; Panel::Category blocks it.
    let mut panel = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{UNCACHED_MAGNET}"),
        ROUTES,
        true,
        &[cached_magnet_reply(), uncached_magnet_reply()],
    );
    panel.action("add.review.category");
    assert!(panel.action("add.cachedOnly").is_none());
    assert!(panel.rows[1].via == Route::Torrent);
    panel.action("add.review.open");
    panel.action("add.cachedOnly");
    assert!(panel.rows[0].only_if_cached);
    assert!(panel.rows[1].via == Route::LocalMagnet);
    assert_eq!(panel.control.as_deref(), Some("add.review.done"));
}

#[test]
fn banner_button_renders_prominently_without_overlapping_review_rows() {
    use mdshared_text::Bitmap;
    use mdshared_ui::gfx::{Gfx, Painter};

    let mut a = reviewed_batch(
        &format!("{CACHED_MAGNET}\n{UNCACHED_MAGNET}\n{WEB_A}\n{WEB_B}"),
        ROUTES,
        true,
        &[
            cached_magnet_reply(),
            uncached_magnet_reply(),
            ordinary_reply(),
            ordinary_reply(),
        ],
    );
    let mut gfx = Gfx::new();
    for (w, h) in [(1280u32, 720u32), (700, 528)] {
        let mut bmp = Bitmap::new(w, h);
        let bounds = Rect::new(0., 0., w as f32, h as f32);
        let mut hits = Vec::new();
        {
            let mut p = Painter::new(&mut bmp, &mut gfx, 1.);
            draw(&mut p, bounds, &mut a, true, &mut |r, id| {
                hits.push((id.to_owned(), r));
            });
        }
        let btn = hits
            .iter()
            .find(|(id, _)| id == "add.cachedOnly")
            .map(|(_, r)| *r)
            .expect("missing add.cachedOnly control");
        assert!(btn.w >= 140. && btn.h >= 18.);

        // Every review row and route selector must sit cleanly below the banner button without overlap.
        for id in [
            "add.row.0",
            "add.row.1",
            "add.row.2",
            "add.row.3",
            "add.route.0",
            "add.route.1",
            "add.route.2",
            "add.route.3",
        ] {
            let r = hits
                .iter()
                .find(|(name, _)| name == id)
                .map(|(_, r)| *r)
                .unwrap_or_else(|| panic!("missing {id}"));
            assert!(
                r.y >= btn.bottom(),
                "{id} ({r:?}) overlaps cached-only button ({btn:?})"
            );
        }
    }

    // Also verify Panel::Links renders the button cleanly alongside the package password slot.
    a.action("add.review.open");
    let mut bmp = Bitmap::new(1280, 720);
    let bounds = Rect::new(0., 0., 1280., 720.);
    let mut panel_hits = Vec::new();
    {
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.);
        draw(&mut p, bounds, &mut a, true, &mut |r, id| {
            panel_hits.push((id.to_owned(), r));
        });
    }
    assert!(panel_hits.iter().any(|(id, _)| id == "add.cachedOnly"));
    a.action("add.review.done");

    // Applying cached-only replaces the button with the applied badge (no duplicate button hit target).
    a.action("add.cachedOnly");
    let mut after_hits = Vec::new();
    {
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.);
        draw(&mut p, bounds, &mut a, false, &mut |r, id| {
            after_hits.push((id.to_owned(), r));
        });
    }
    assert!(!after_hits.iter().any(|(id, _)| id == "add.cachedOnly"));
    for id in ["add.route.0", "add.route.1", "add.route.2", "add.route.3"] {
        assert!(
            after_hits.iter().any(|(name, _)| name == id),
            "missing {id}"
        );
    }
}
