use super::*;

#[derive(Debug, PartialEq)]
pub(super) enum Frame {
    Full,
    Region(Rect),
    Rates(Rect, Rect),
    Spark(Rect, Vec<(f32, f32)>),
    Unchanged,
}

impl Desktop {
    // Production IPC wraps both local and remote updates with the connection
    // epoch. Inspect only the current payload; apply still owns dispatch.
    pub(super) fn frame_plan(&self, update: &Update) -> Frame {
        let payload = match update {
            Update::Scoped(epoch, inner) if *epoch == self.managed.epoch => inner.as_ref(),
            _ => update,
        };
        if let Some(frame) = self.progress_frame(payload) {
            frame
        } else if let Some(rect) = self.spark_damage(payload) {
            if let Some(panel) = self.history_bounds {
                // The expanded plot spans the shell above its footer.
                return Frame::Region(
                    Rect::new(panel.x, panel.y, panel.w, rect.bottom() - panel.y).inset(-2.),
                );
            }
            // Keep only the displayed minute for comparison after ingesting
            // the complete timestamped series.
            Frame::Spark(rect, self.history.clone())
        } else if !self.activation_waiting() {
            self.inspector_frame(payload)
        } else {
            Frame::Full
        }
    }

    // A collapsed chart still samples for its status-bar sparkline. Paint
    // that control plus the plot when expanded. Drawing also rearms history.
    pub(super) fn spark_damage(&self, update: &Update) -> Option<Rect> {
        let Update::Reply(msg) = update else {
            return None;
        };
        if self.graph != self.history_bounds.is_some()
            || self.graph && self.graph_summary
            || !self.online
            || !self.shell_input()
            || self.activation_waiting()
            || !self.notice.is_empty()
            || self.undo.is_some()
            || msg["type"] != "speed.historyResult"
            || !msg["payload"]["jobId"].is_null()
            || !msg["payload"]["bytesPerSecond"].is_array()
            || msg["payload"]["ok"] == false
        {
            return None;
        }
        let (kind, job) = self.pending.get(msg["replyTo"].as_str()?)?;
        if kind != "speed.history" || job.is_some() {
            return None;
        }
        self.hits
            .iter()
            .find(|(_, id)| id == "speed")
            .map(|(r, _)| r.inset(-2.))
    }

    // Input can arrive between a Host event and the next frame. Retire the
    // previous list geometry, including inline actions, before accepting it,
    // while keeping toast and notice-banner controls painted over the list.
    pub(super) fn retire_row_hits(&mut self) {
        if !self.shell_input() {
            return;
        }
        let Some(&(view, _)) = self.hits.iter().find(|(_, id)| id == "list:blank") else {
            return;
        };
        self.hits.retain(|(r, id)| {
            if !view.contains(r.cx(), r.cy())
                || matches!(
                    id.as_str(),
                    "change.undo"
                        | "change.dismiss"
                        | "noop"
                        | "added.show"
                        | "added.back"
                        | "added.close"
                        | "dismiss"
                )
            {
                return true;
            }
            if self.pressed.as_ref() == Some(id) && id != "list:blank" {
                self.pressed = None;
            }
            false
        });
    }

    /// Compute damage against the last layout before applying the event batch.
    /// The host unions this with pending input, animations and resize damage.
    pub fn progress_damage(&self, update: &Update) -> Option<Rect> {
        match self.progress_frame(update)? {
            Frame::Region(r) => Some(r),
            _ => None,
        }
    }

    fn progress_frame(&self, update: &Update) -> Option<Frame> {
        let Update::Events(events) = update else {
            return None;
        };
        if events.is_empty()
            || !self.online
            || !self.shell_input()
            || self.active != "all"
            || !self.query.is_empty()
            || self.graph != self.history_bounds.is_some()
            || self.graph && self.graph_summary
            || self.list.sort.is_some()
            || !self.list.groups.is_empty()
            || !self.notice.is_empty()
            || self.undo.is_some()
            || self.jobs.iter().any(|j| j["torrent"].is_object())
        {
            return None;
        }
        let mut unknown_size = false;
        let mut rates = false;
        let mut bottom = 0_f32;
        for event in events {
            let payload = &event["payload"];
            if event["type"] != "job.event"
                || !matches!(payload["eventType"].as_str(), Some("updated" | "progress"))
            {
                return None;
            }
            let job = &payload["job"];
            let id = job["id"].as_str()?;
            let old = self.jobs.iter().find(|j| j["id"] == id)?.as_object()?;
            let new = job.as_object()?;
            rates |= old.get("bytesPerSecond") != new.get("bytesPerSecond");
            // A rate change affects the status bar too. Unknown fields,
            // additions and removals must always take the full redraw path.
            if job["state"] != "downloading"
                || old.len() != new.len()
                || old.iter().any(|(key, value)| match new.get(key) {
                    None => true,
                    Some(other) => {
                        !matches!(
                            key.as_str(),
                            "receivedBytes"
                                | "progress"
                                | "estimatedRemaining"
                                | "updatedAt"
                                | "bytesPerSecond"
                        ) && value != other
                    }
                })
            {
                return None;
            }
            unknown_size |= job["totalBytes"].as_u64().unwrap_or(0) == 0;
            for (rect, key) in &self.hits {
                if key.strip_prefix("row:") == Some(id) {
                    bottom = bottom.max(rect.bottom());
                }
            }
        }
        let view = self.hits.iter().find(|(_, id)| id == "list:blank")?.0;
        let mut left = view.right();
        for (rect, id) in &self.hits {
            // A partially scrolled column may expose only its resize grip.
            if let Some(col) = id
                .strip_prefix("sort:")
                .or_else(|| id.strip_prefix("list:resize:"))
                && (matches!(col, "status" | "eta" | "lastTry")
                    || (rates && col == "rate")
                    || (unknown_size && col == "size"))
            {
                // The previous divider owns the first half-grip of this cell.
                left = left.min((rect.x - crate::list::GRIP_HALF_WIDTH).max(view.x));
            }
        }
        let mut r = Rect::new(left, view.y, view.right() - left, (bottom - view.y).max(0.));
        if self.pane.w > 0. {
            let top = r.y.min(self.pane.y);
            let pane_bottom = if self.inspector.tab == 0
                && self.list.selected.len() == 1
                && let Some((tab, _)) = self.hits.iter().find(|(_, k)| k == "inspector.tab:0")
            {
                // Overview starts 12 DIP below tabs. Scrolling can only
                // move it upward. Segment and history replies redraw fully.
                (tab.bottom() + 12. + crate::inspector::HTTP_PROGRESS_HEIGHT)
                    .min(self.pane.bottom())
            } else {
                self.pane.bottom()
            };
            r = Rect::new(
                left.min(self.pane.x),
                top,
                self.pane.right() - left.min(self.pane.x),
                r.bottom().max(pane_bottom) - top,
            );
        }
        if r.w <= 0. {
            return None;
        }
        let rows = r.inset(-2.);
        Some(if rates {
            Frame::Rates(rows, self.status_bounds?)
        } else {
            Frame::Region(rows)
        })
    }
}

#[test]
fn expanded_history_updates_plot_and_footer_without_repainting_the_list() {
    for scale in [1., 1.5] {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[],"settings":{}}),
        });
        ui.command("speed");
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let bounds = Rect::new(0., 0., 1300., 800.);
        let mut image = mdshared_text::Bitmap::new((1300. * scale) as u32, (800. * scale) as u32);
        ui.draw(&mut Painter::new(&mut image, &mut gfx, scale), bounds);
        let panel = ui.history_bounds.unwrap();
        let footer = ui.hits.iter().find(|(_, id)| id == "speed").unwrap().0;
        ui.pending
            .insert("series".into(), ("speed.history".into(), None));
        let update = Update::Scoped(
            ui.managed.epoch,
            Box::new(Update::Reply(json!({
                "type":"speed.historyResult","replyTo":"series",
                "payload":{"start":"2026-12-15T12:00:00Z","intervalSeconds":10,"bytesPerSecond":[90,0,100,500,200,700]}
            }))),
        );
        let Frame::Region(r) = ui.frame_plan(&update) else {
            panic!("expected expanded damage")
        };
        assert!(r.y > bounds.cy() && r.y <= panel.y && r.bottom() >= footer.bottom());
        ui.apply(update);
        let before = image.pixels.clone();
        let mut p = Painter::new(&mut image, &mut gfx, scale);
        p.clip(r);
        ui.draw(&mut p, bounds);
        let hits = ui.hits.clone();
        let mut full = mdshared_text::Bitmap::new(image.width, image.height);
        ui.draw(&mut Painter::new(&mut full, &mut gfx, scale), bounds);
        assert!(before != image.pixels);
        assert!(full.pixels == image.pixels);
        assert_eq!(hits, ui.hits);
    }
}

#[test]
fn collapsed_history_changes_only_the_footer_sparkline() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({}),
        snapshot: json!({"jobs":[],"settings":{}}),
    });
    let bounds = Rect::new(0., 0., 1300., 800.);
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    for scale in [1., 1.5] {
        ui.history.clear();
        let mut image = mdshared_text::Bitmap::new((1300. * scale) as u32, (800. * scale) as u32);
        ui.draw(&mut Painter::new(&mut image, &mut gfx, scale), bounds);
        ui.pending
            .insert("total".into(), ("speed.history".into(), None));
        let update = Update::Reply(json!({"type":"speed.historyResult","replyTo":"total",
            "payload":{"bytesPerSecond":[1,5,2,9,0,1]}}));
        let update = Update::Scoped(ui.managed.epoch, Box::new(update));
        let Frame::Spark(damage, old) = ui.frame_plan(&update) else {
            panic!("expected footer damage")
        };
        assert_eq!(old, ui.history);
        assert!(damage.h < 30.);
        ui.graph = true;
        assert_eq!(ui.frame_plan(&update), Frame::Full);
        ui.graph = false;
        ui.apply(update);
        let before = image.pixels.clone();
        let mut p = Painter::new(&mut image, &mut gfx, scale);
        p.clip(damage);
        ui.draw(&mut p, bounds);
        assert!(before != image.pixels);
        let mut full = mdshared_text::Bitmap::new(image.width, image.height);
        ui.draw(&mut Painter::new(&mut full, &mut gfx, scale), bounds);
        assert!(full.pixels == image.pixels);
    }
}

#[test]
fn removed_rows_and_shifted_neighbors_cannot_be_clicked_before_repaint() {
    let mut ui = Desktop::default();
    ui.apply(Update::Ready {
        hello: json!({}),
        snapshot: json!({"jobs":[{"id":"a"},{"id":"b"}],"settings":{}}),
    });
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut image = mdshared_text::Bitmap::new(1300, 800);
    let mut draw = |ui: &mut Desktop| {
        ui.draw(
            &mut Painter::new(&mut image, &mut gfx, 1.),
            Rect::new(0., 0., 1300., 800.),
        )
    };
    draw(&mut ui);
    let first = ui.hits.iter().find(|(_, id)| id == "row:a").unwrap().0;
    ui.pressed = Some("row:a".into());
    ui.apply(Update::Events(vec![
        json!({"type":"job.event","payload":{"eventType":"removed","job":{"id":"a"}}}),
    ]));
    assert!(ui.pressed.is_none());
    assert!(!ui.hits.iter().any(|(_, id)| focus::row(id)));
    assert!(ui.hits.iter().any(|(_, id)| id == "menu"));
    draw(&mut ui);
    assert_eq!(ui.target(first.cx(), first.cy()), "row:b");
}

#[test]
fn retire_row_hits_preserves_toast_added_and_notice_hits_and_pressed_state() {
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let mut image = mdshared_text::Bitmap::new(1300, 800);
    let bounds = Rect::new(0., 0., 1300., 800.);
    let mut draw = |ui: &mut Desktop| ui.draw(&mut Painter::new(&mut image, &mut gfx, 1.), bounds);

    let new_desktop = || {
        let mut ui = Desktop::default();
        ui.apply(Update::Ready {
            hello: json!({"capabilities":["removeSelectionGuard"]}),
            snapshot: json!({"jobs":[
                {"id":"a","fileName":"a.zip","state":"completed"},
                {"id":"b","fileName":"b.zip","state":"completed"}
            ],"settings":{}}),
        });
        ui
    };
    let add_event = |id: &str| {
        Update::Events(vec![
            json!({"type":"job.event","payload":{"eventType":"added","job":{"id":id,"fileName":"new.zip","state":"downloading"}}}),
        ])
    };
    let remove_event = |id: &str| {
        Update::Events(vec![
            json!({"type":"job.event","payload":{"eventType":"removed","job":{"id":id}}}),
        ])
    };

    // 1. Undo toast controls: change.undo, change.dismiss, and noop.
    for (target_id, is_add) in [
        ("change.undo", true),
        ("change.undo", false),
        ("change.dismiss", true),
        ("change.dismiss", false),
        ("noop", true),
        ("noop", false),
    ] {
        let mut ui = new_desktop();
        ui.offer_cleanup(vec![json!({"id":"a","state":"completed"})], false);
        draw(&mut ui);
        let view = ui.hits.iter().find(|(_, id)| id == "list:blank").unwrap().0;
        let rect = ui.hits.iter().find(|(_, id)| id == target_id).unwrap().0;
        assert!(
            view.contains(rect.cx(), rect.cy()),
            "{target_id} should overlap list view"
        );
        ui.pressed = Some(target_id.into());
        ui.apply(if is_add {
            add_event("c")
        } else {
            remove_event("b")
        });
        assert_eq!(ui.pressed.as_deref(), Some(target_id));
        // For "noop", test a point inside the toast bar that isn't covered by undo/dismiss buttons.
        let (px, py) = if target_id == "noop" {
            (rect.x + 8., rect.cy())
        } else {
            (rect.cx(), rect.cy())
        };
        assert_eq!(ui.target(px, py), target_id);
        assert!(!ui.hits.iter().any(|(_, id)| focus::row(id)));
        assert!(!ui.hits.iter().any(|(_, id)| id == "list:blank"));
    }

    // Pressing a row while an undo toast is visible still clears the row press,
    // while keeping the toast hits intact.
    {
        let mut ui = new_desktop();
        ui.offer_cleanup(vec![json!({"id":"a","state":"completed"})], false);
        draw(&mut ui);
        let undo_r = ui
            .hits
            .iter()
            .find(|(_, id)| id == "change.undo")
            .unwrap()
            .0;
        ui.pressed = Some("row:a".into());
        ui.apply(remove_event("a"));
        assert!(ui.pressed.is_none());
        assert_eq!(ui.target(undo_r.cx(), undo_r.cy()), "change.undo");
        assert!(!ui.hits.iter().any(|(_, id)| focus::row(id)));
    }

    // 2. Provider added banner controls: added.show, added.back, added.close.
    let make_added = || {
        let mut p = crate::provider::Provider::default();
        p.open("torbox", &json!({"capabilities":["remote"]}), &[])
            .unwrap();
        p.reply(
            "remote.account.result",
            &json!({"ok":true,"accounts":[{"provider":"torbox","hasKey":true,"capabilities":["catalog"],"itemKinds":["webdl"]}]}),
        );
        let _ = p.action("provider.next");
        p.reply(
            "remote.item.result",
            &json!({"ok":true,"offset":0,"hasMore":false,"items":[{
                "provider":"torbox","kind":"webdl","itemId":"one","name":"one","stage":"ready",
                "size":1024,"fileCount":1,"files":[{"relativePath":"a.bin","fileId":"a","size":1024,"selectable":true}]
            }]}),
        );
        let _ = p.action("provider.download");
        p.reply(
            "remote.addResult",
            &json!({"ok":true,"job":{"provider":"torbox","id":"new","kind":"webdl","itemId":"one","state":"waiting"}}),
        );
        p.take_added().expect("expected provider added notice")
    };
    for (target_id, is_add) in [
        ("added.show", true),
        ("added.show", false),
        ("added.back", true),
        ("added.back", false),
        ("added.close", true),
        ("added.close", false),
    ] {
        let mut ui = new_desktop();
        ui.provider_added = Some(make_added());
        draw(&mut ui);
        let view = ui.hits.iter().find(|(_, id)| id == "list:blank").unwrap().0;
        let rect = ui.hits.iter().find(|(_, id)| id == target_id).unwrap().0;
        assert!(
            view.contains(rect.cx(), rect.cy()),
            "{target_id} should overlap list view"
        );
        ui.pressed = Some(target_id.into());
        ui.apply(if is_add {
            add_event("c")
        } else {
            remove_event("b")
        });
        assert_eq!(ui.pressed.as_deref(), Some(target_id));
        assert_eq!(ui.target(rect.cx(), rect.cy()), target_id);
        assert!(!ui.hits.iter().any(|(_, id)| focus::row(id)));
    }

    // 3. Notice banner dismiss hit.
    for is_add in [true, false] {
        let mut ui = new_desktop();
        ui.notice = "Temporary status message.".into();
        draw(&mut ui);
        let view = ui.hits.iter().find(|(_, id)| id == "list:blank").unwrap().0;
        let rect = ui.hits.iter().find(|(_, id)| id == "dismiss").unwrap().0;
        assert!(
            view.contains(rect.cx(), rect.cy()),
            "dismiss should overlap list view"
        );
        ui.pressed = Some("dismiss".into());
        ui.apply(if is_add {
            add_event("c")
        } else {
            remove_event("b")
        });
        assert_eq!(ui.pressed.as_deref(), Some("dismiss"));
        assert_eq!(ui.target(rect.cx(), rect.cy()), "dismiss");
        assert!(!ui.hits.iter().any(|(_, id)| focus::row(id)));
    }
}

#[test]
fn changing_rates_match_full_paint_in_both_regions() {
    for (scale, graph) in [(1., false), (1.5, true), (1.5, false), (1., true)] {
        let mut ui = Desktop::default();
        let mut job = json!({"id":"a","fileName":"a.zip","state":"downloading","receivedBytes":1,
            "totalBytes":100,"progress":0.01,"bytesPerSecond":5});
        ui.apply(Update::Ready {
            hello: json!({}),
            snapshot: json!({"jobs":[job],"settings":{}}),
        });
        ui.select("a");
        ui.graph = graph;
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let bounds = Rect::new(0., 0., 1300., 800.);
        let mut image = mdshared_text::Bitmap::new((1300. * scale) as u32, (800. * scale) as u32);
        ui.draw(&mut Painter::new(&mut image, &mut gfx, scale), bounds);
        for rate in [120000000, 0, 2048] {
            job["bytesPerSecond"] = json!(rate);
            let update = Update::Events(vec![
                json!({"type":"job.event","payload":{"eventType":"updated","job":job}}),
            ]);
            let Frame::Rates(rows, footer) = ui.frame_plan(&update) else {
                panic!("expected two regions")
            };
            assert!(rows.bottom() < footer.y);
            ui.apply(update);
            for r in [rows, footer] {
                let mut p = Painter::new(&mut image, &mut gfx, scale);
                p.clip(r);
                ui.draw(&mut p, bounds);
            }
            let hits = ui.hits.clone();
            let mut full = mdshared_text::Bitmap::new(image.width, image.height);
            ui.draw(&mut Painter::new(&mut full, &mut gfx, scale), bounds);
            assert_eq!(ui.hits, hits);
            assert!(
                image.pixels == full.pixels,
                "scale {scale}, graph {graph}, rate {rate}"
            );
        }
    }
}

#[test]
fn clipped_http_progress_matches_full_draw_and_structural_updates_fall_back() {
    let mut ui = Desktop::default();
    let job = json!({"id":"a","fileName":"a.zip","state":"downloading","receivedBytes":1,
        "updatedAt":"2026-12-15T09:00:00Z",
        "totalBytes":100,"progress":0.01,"bytesPerSecond":5,"estimatedRemaining":"00:00:20"});
    ui.apply(Update::Ready {
        hello: json!({}),
        snapshot: json!({"jobs":[job,{"id":"other","fileName":"b.zip","state":"paused","canResume":true}],"settings":{}}),
    });
    for i in 0..12 {
        ui.jobs
            .push(json!({"id":format!("done-{i}"),"fileName":"complete.txt","state":"completed"}));
    }
    ui.jobs.push(
        json!({"id":"lost","fileName":"lost.zip","state":"failed","failure":{"kind":"expiredUrl"}}),
    );
    ui.select("a");
    if !ui.list.visible("lastTry") {
        ui.list.toggle_column("lastTry");
    }
    let event = |j: &Value| {
        Update::Events(vec![
            json!({"type":"job.event","payload":{"eventType":"progress","job":j}}),
        ])
    };
    let mut gfx = mdshared_ui::gfx::Gfx::new();
    let bounds = Rect::new(0., 0., 1300., 800.);
    for (scale, hidden) in [(1.5, false), (1., true), (1., false), (1.5, true)] {
        ui.hide_inspector = hidden;
        let mut image = mdshared_text::Bitmap::new((1300. * scale) as u32, (800. * scale) as u32);
        ui.draw(&mut Painter::new(&mut image, &mut gfx, scale), bounds);
        let mut next = job.clone();
        if !hidden {
            next["receivedBytes"] = json!(80);
            next["progress"] = json!(0.8);
            next["estimatedRemaining"] = json!("00:00:04");
            next["updatedAt"] = json!("2026-12-16T12:00:00Z");
        }
        let damage = ui.progress_damage(&event(&next)).unwrap();
        let scoped = |epoch| Update::Scoped(epoch, Box::new(event(&next)));
        ui.command("speed");
        assert!(ui.graph);
        assert_eq!(ui.frame_plan(&scoped(ui.managed.epoch)), Frame::Full);
        ui.command("speed");
        assert!(!ui.graph);
        assert_eq!(
            ui.frame_plan(&scoped(ui.managed.epoch)),
            Frame::Region(damage)
        );
        assert_eq!(
            ui.frame_plan(&scoped(ui.managed.epoch.wrapping_add(1))),
            Frame::Full
        );
        assert!(damage.w < bounds.w && damage.h < bounds.h / 2.);
        let before = image.pixels.clone();
        ui.apply(scoped(ui.managed.epoch));
        let mut p = Painter::new(&mut image, &mut gfx, scale);
        p.clip(damage);
        ui.draw(&mut p, bounds);
        let clipped_hits = ui.hits.clone();
        let lost = clipped_hits
            .iter()
            .find(|(_, key)| key == "refreshUrl:lost")
            .expect("visible recovery shortcut")
            .0;
        assert!(lost.y > damage.bottom());
        assert!(image.pixels != before);
        let mut full = mdshared_text::Bitmap::new(image.width, image.height);
        ui.draw(&mut Painter::new(&mut full, &mut gfx, scale), bounds);
        assert_eq!(clipped_hits, ui.hits);
        assert_eq!(
            image
                .pixels
                .iter()
                .zip(&full.pixels)
                .filter(|(a, b)| a != b)
                .count(),
            0
        );
        for (key, value) in [
            ("bytesPerSecond", json!(50)),
            ("state", json!("paused")),
            ("fileName", json!("b.zip")),
        ] {
            let mut change = next.clone();
            change[key] = value;
            assert!(ui.progress_damage(&event(&change)).is_none());
        }
        ui.list.sort = Some("status");
        assert!(ui.progress_damage(&event(&next)).is_none());
        ui.list.sort = None;
    }
}
