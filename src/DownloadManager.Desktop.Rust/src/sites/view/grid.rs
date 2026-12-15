use super::*;

pub(super) fn compact_size(bytes: i64) -> String {
    size(bytes).replace(".0 ", " ")
}

fn file_count(n: i64) -> String {
    let digits = n.to_string();
    let mut label = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            label.push(',');
        }
        label.push(digit);
    }
    label
}

fn progress_label(active: &str, progress: f32) -> String {
    format!("{active} {:.1}%", progress * 100.).replace(".0%", "%")
}

fn active_ink(dark: bool, upload: bool) -> Rgb {
    match (dark, upload) {
        (true, false) => [109, 179, 242],
        (true, true) => [240, 163, 94],
        (false, false) => [27, 101, 180],
        (false, true) => [179, 92, 0],
    }
}

fn transfer_status(state: &str, pal: Palette) -> (String, Rgb) {
    match state {
        "failed" => (
            "Failed".into(),
            if pal.dark {
                [245, 139, 139]
            } else {
                [179, 38, 30]
            },
        ),
        "done" => (
            "Completed".into(),
            if pal.dark {
                [93, 200, 121]
            } else {
                [27, 113, 48]
            },
        ),
        "stopped" => ("Stopped".into(), pal.warn),
        "waiting" => ("Waiting".into(), pal.muted),
        "skipped" => ("Skipped".into(), pal.muted),
        "canceled" => ("Canceled".into(), pal.muted),
        other => (other.to_owned(), pal.muted),
    }
}

// The name column takes the remaining space, even when commands are visible.
fn column(row: Rect, i: usize) -> Rect {
    let widths = [row.w - 736., 80., 150., 80., 96., 330.];
    r(
        row.x + widths[..i].iter().sum::<f32>() + 8.,
        row.y,
        widths[i] - 16.,
        row.h,
    )
}

impl Ui<'_, '_> {
    // Right-align commands and leave the remaining rectangle for text or tabs.
    pub(super) fn activity_buttons(
        &mut self,
        b: Rect,
        row: &str,
        arg: &str,
        actions: &[(&str, &str)],
    ) -> Rect {
        self.draw_actions(b, row, arg, actions, false)
    }

    fn draw_actions(
        &mut self,
        mut b: Rect,
        row: &str,
        arg: &str,
        actions: &[(&str, &str)],
        inline: bool,
    ) -> Rect {
        let widths: Vec<_> = actions
            .iter()
            .map(|(_, label)| {
                self.p.measure(Face::Ui, 12., label).ceil() + if row == "bulk" { 28. } else { 19. }
            })
            .collect();
        let scale = (b.w / widths.iter().sum::<f32>().max(1.)).clamp(0., 1.);
        for ((op, label), w) in actions.iter().zip(widths).rev() {
            let id = if row == "bulk" {
                format!("bulk:{op}")
            } else {
                format!("{row}:{op}:{arg}")
            };
            let width = w * scale;
            b.w -= width;
            let gap = if row == "bulk" { 8. } else { 4. };
            let button = r(b.right() + gap, b.y, width - gap, b.h);
            if !inline {
                self.btn(button, &id, label, false);
            } else {
                let clip = self.p.clip(button);
                self.p
                    .text_center(Face::Ui, 12., button, label, self.pal.muted);
                self.p.restore(clip);
                self.hit(button, &id);
            }
        }
        b
    }

    pub(super) fn chips(&mut self, b: Rect, buttons: [(&str, &str, bool); 3]) {
        let pal = self.pal;
        let widths = buttons.map(|(_, label, on)| {
            self.p
                .measure(if on { Face::Semibold } else { Face::Ui }, 12., label)
                + if on { 25. } else { 22. }
        });
        let gap = if buttons[0].0.starts_with("tab:") {
            8.
        } else {
            6.
        };
        let scale = ((b.w - 2. * gap) / widths.iter().sum::<f32>()).clamp(0., 1.);
        let mut x = b.x;
        for ((id, label, on), width) in buttons.into_iter().zip(widths) {
            let chip = r(x, b.y, width * scale, b.h);
            let fill = if on {
                pal.on
            } else if pal.dark {
                [26; 3]
            } else {
                pal.field
            };
            self.p
                .frame(chip, 12.5, fill, if on { pal.accent } else { pal.line });
            let clip = self.p.clip(chip);
            self.p.text_center(
                if on { Face::Semibold } else { Face::Ui },
                12.,
                chip,
                label,
                if on { pal.text } else { pal.muted },
            );
            self.p.restore(clip);
            self.hit(chip, id);
            x = chip.right() + gap;
        }
    }

    pub(super) fn badge(&mut self, b: Rect, label: &str) {
        let pal = self.pal;
        let (fill, line, ink) = match label {
            "Newer" if pal.dark => ([74, 163, 240], [74, 163, 240], [11, 26, 36]),
            "Newer" => (pal.accent, pal.accent, pal.on_accent),
            "Local only" | "Older here" | "Different" | "Newer here" | "Older" => {
                (pal.field, pal.warn, pal.warn)
            }
            _ => (pal.field, pal.line, pal.muted),
        };
        let face = if label == "Newer" {
            Face::Semibold
        } else {
            Face::Ui
        };
        let width = (self.p.measure(face, 11., label) + 18.).min(b.w);
        let chip = r(b.x + 2., b.cy() - 10.5, width, 21.);
        self.p.frame(chip, 10.5, fill, line);
        let clip = self.p.clip(chip);
        self.p.text_center(face, 11., chip, label, ink);
        self.p.restore(clip);
    }

    pub(super) fn right_text(&mut self, b: Rect, label: &str, ink: Rgb) {
        let w = self.p.measure(Face::Ui, 12., label).min(b.w);
        self.p
            .text(Face::Ui, 12., b.right() - w, b.cy(), label, ink, w + 1.);
    }

    pub(super) fn transfer_header(&mut self, b: Rect) {
        let pal = self.pal;
        self.p.fill(b, pal.page);
        for y in [b.y - 1., b.bottom()] {
            self.p.fill(r(b.x, y, b.w, 1.), pal.line);
        }
        for (i, label) in [
            "File Name",
            "Size",
            "Status",
            "Time left",
            "Transfer rate",
            "Description",
        ]
        .into_iter()
        .enumerate()
        {
            let cell = column(b, i);
            let x = if matches!(i, 1 | 3 | 4) {
                cell.right() - self.p.measure(Face::Semibold, 12., label)
            } else {
                cell.x
            };
            self.p
                .text(Face::Semibold, 12., x, cell.cy(), label, pal.muted, cell.w);
        }
    }

    pub(super) fn transfer_row(&mut self, s: &Sites, t: &Value, b: Rect, detail: bool) {
        let pal = self.pal;
        let id = text(t, "id");
        let state = text(t, "state");
        let (verb, active) = match text(t, "direction") {
            "download" => ("Download", "Downloading"),
            "upload" => ("Upload", "Uploading"),
            _ => ("Copy", "Copying"),
        };
        let route = s.batch_route(t, false).replace(" → ", " to ");
        let picked = rows(t, "picked")
            .first()
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty());
        let files = num(t, "files");
        let count = num(t, "pickedCount");
        let caption = match picked {
            None if verb == "Copy" => format!("Copy from {route}"),
            _ if count > 1
                && count == files
                && num(t, "folders") == 0
                && num(t, "filesSkipped") == 0 =>
            {
                format!("{verb} {} files", file_count(files))
            }
            _ if count > 1 => format!("{verb} {} items", file_count(count)),
            Some(first) if files > 1 => format!("{verb} {first} ({} files)", file_count(files)),
            Some(first) => format!("{verb} {first}"),
            None if files > 1 => format!("{verb} {} files", file_count(files)),
            None => format!("{verb} {route}"),
        };
        let mut extra = s.activity_actions(t, None);
        let fix = extra.iter().any(|(op, _)| *op == "fix");
        extra.retain(|(op, _)| *op != "fix");
        let title = column(b, 0);
        self.transfer_rule(b);
        let hovered = self.active && b.contains(self.pointer.0, self.pointer.1);
        let disclose = detail || fix || hovered;
        let indent = if disclose { 19. } else { 0. };
        if disclose {
            self.p.text_center(
                Face::Ui,
                10.,
                r(title.x, b.y, 16., b.h),
                if detail { "⌄" } else { "›" },
                pal.muted,
            );
        }
        self.p.text(
            Face::Ui,
            12.,
            title.x + indent,
            b.cy(),
            &caption,
            pal.text,
            title.w - indent - 3.,
        );
        // The entire row is a hover target, including the route. Register
        // specific buttons last so they take precedence over expansion.
        self.hit(b, &format!("batch:get:{id}"));
        self.right_text(column(b, 1), &compact_size(num(t, "bytes")), pal.text);
        let mut status = column(b, 2);
        if fix {
            let label = match text(t, "problem") {
                "hostKeyChanged" | "hostKeyNotAccepted" => "Check the key",
                "certificateNotTrusted" => "Check the certificate",
                "signInNeeded" => "Sign in",
                _ => "Fix",
            };
            let width = (self.p.measure(Face::Ui, 11., label) + 15.).min(status.w);
            let button = r(status.right() - width, b.cy() - 10., width, 20.);
            self.p.frame(
                button,
                5.,
                if pal.dark { [41; 3] } else { pal.field },
                pal.line,
            );
            self.p.text_center(Face::Ui, 11., button, label, pal.text);
            self.hit(button, &format!("batch:fix:{id}"));
            status.w = (button.x - status.x - 4.).max(0.);
        }
        let total = num(t, "bytes").saturating_sub(num(t, "bytesSetAside"));
        let moving = state == "running" && t["retryAt"].is_null();
        let progress = (num(t, "bytesDone") as f64 / total.max(1) as f64).clamp(0., 1.) as f32;
        let (label, color) = match state {
            "running" if !moving => ("Retrying".into(), pal.warn),
            "running" => {
                let label = if total > 0 {
                    progress_label(active, progress)
                } else {
                    active.into()
                };
                (label, active_ink(pal.dark, verb == "Upload"))
            }
            "paused" if t["waitsForSchedule"] == true => (
                if hovered {
                    "Waiting for schedule"
                } else {
                    "Waiting"
                }
                .into(),
                pal.muted,
            ),
            "paused" => ("Paused".into(), pal.warn),
            _ => transfer_status(state, pal),
        };
        let bar = moving && total > 0;
        if !fix || self.p.measure(Face::Ui, 12., &label) <= status.w {
            self.p.text(
                Face::Ui,
                12.,
                status.x,
                b.cy() - if bar { 4. } else { 0. },
                &label,
                color,
                status.w,
            );
        }
        if bar {
            let track = r(status.x, b.y + 22., status.w, 5.);
            self.p.rbox(track, 2.5, pal.line);
            let clip = self
                .p
                .clip(r(track.x, track.y, track.w * progress, track.h));
            self.p.rbox(
                track,
                2.5,
                if pal.dark {
                    [74, 163, 240]
                } else {
                    [31, 111, 197]
                },
            );
            self.p.restore(clip);
        }
        if let Some(seconds) = t["secondsLeft"].as_u64() {
            let time = if seconds >= 3600 {
                format!("{}h {}m", seconds / 3600, seconds / 60 % 60)
            } else if seconds >= 60 {
                format!("{}m {:02}s", seconds / 60, seconds % 60)
            } else {
                format!("{seconds}s")
            };
            self.right_text(column(b, 3), &time, pal.muted);
        }
        if num(t, "speed") > 0 {
            self.right_text(
                column(b, 4),
                &format!("{}/s", compact_size(num(t, "speed"))),
                pal.text,
            );
        }
        let description = column(b, 5);
        if hovered {
            let mut actions = transfer::actions(t);
            actions.append(&mut extra);
            if !actions.is_empty() {
                self.activity_buttons(
                    r(description.x, b.y + 3., description.w, 25.),
                    "batch",
                    id,
                    &actions,
                );
                return;
            }
        }
        let note = ["firstFailedError", "message", "retryReason"]
            .into_iter()
            .map(|k| text(t, k))
            .find(|v| !v.is_empty());
        let info = match note {
            Some(reason) if state != "done" => reason.to_owned(),
            _ => {
                let mut route = if self.host.is_none() && !text(t, "localFolder").is_empty() {
                    let local = text(t, "localFolder");
                    let remote = text(t, "siteName");
                    match text(t, "direction") {
                        "download" => format!("{remote} to {local}"),
                        "upload" => format!("{local} to {remote} {}", text(t, "remoteFolder")),
                        _ => s.batch_route(t, true).replace(" → ", " to "),
                    }
                } else {
                    s.batch_route(t, true).replace(" → ", " to ")
                };
                if let Some(message) = note {
                    route.push_str(" · ");
                    route.push_str(message);
                } else if t["conflict"] == "skip" && moving {
                    route.push_str(" · only new files");
                }
                for (key, label) in [("filesSkipped", "skipped"), ("filesStopped", "stopped")] {
                    let n = num(t, key);
                    if n > 0 && !note.is_some_and(|message| message.contains(label)) {
                        route.push_str(&format!(" · {n} {label}"));
                    }
                }
                route
            }
        };
        if description.w < 10. {
            return;
        }
        self.p.text(
            Face::Ui,
            12.,
            description.x,
            b.cy(),
            &info,
            pal.muted,
            description.w,
        );
    }

    fn transfer_rule(&mut self, b: Rect) {
        let ink = if self.pal.dark { [31; 3] } else { [246; 3] };
        self.p.fill(r(b.x, b.bottom(), b.w, 1.), ink);
    }

    pub(super) fn transfer_file_row(
        &mut self,
        t: &Value,
        f: &Value,
        b: Rect,
        index: usize,
        actions: &[(&str, &str)],
    ) {
        let pal = self.pal;
        let path = text(f, "path");
        let name = column(b, 0);
        let actions = if self.active && b.contains(self.pointer.0, self.pointer.1) {
            actions
        } else {
            &[]
        };
        let primary = actions
            .first()
            .is_some_and(|(op, _)| matches!(*op, "stopFile" | "startFile"));
        let (controls, destinations) = actions.split_at(usize::from(primary));
        let space = self.draw_actions(
            r(name.x + 26., b.y + 4., name.w - 26., 23.),
            "file",
            &index.to_string(),
            controls,
            true,
        );
        self.transfer_rule(b);
        self.p
            .text(Face::Ui, 12., space.x, b.cy(), path, pal.muted, space.w);
        self.right_text(column(b, 1), &compact_size(num(f, "size")), pal.muted);
        let status = column(b, 2);
        let (label, ink) = match text(f, "state") {
            "running" => {
                let active = match text(t, "direction") {
                    "upload" => "Uploading",
                    "download" => "Downloading",
                    _ => "Copying",
                };
                let mut label = active.to_owned();
                if let Some(m) = rows(t, "moving").iter().find(|m| text(m, "path") == path) {
                    let total = num(m, "size");
                    if total > 0 {
                        label = progress_label(
                            active,
                            (num(m, "bytesDone") as f32 / total as f32).clamp(0., 1.),
                        );
                    }
                    if num(m, "speed") > 0 {
                        self.right_text(
                            column(b, 4),
                            &format!("{}/s", compact_size(num(m, "speed"))),
                            pal.text,
                        );
                    }
                }
                (label, active_ink(pal.dark, t["direction"] == "upload"))
            }
            other => transfer_status(other, pal),
        };
        self.p
            .text(Face::Ui, 12., status.x, b.cy(), &label, ink, status.w);
        let mut description = column(b, 5);
        if !destinations.is_empty() {
            description.w = self
                .draw_actions(
                    r(description.x, b.y + 4., description.w, 23.),
                    "file",
                    &index.to_string(),
                    destinations,
                    true,
                )
                .w;
        }
        let mut note = text(f, "error").to_owned();
        if note.is_empty() && !folder(f) && matches!(text(f, "state"), "running" | "done") {
            let target = text(f, "target");
            note = format!("Saved as {}", if target.is_empty() { path } else { target });
        }
        self.p.text(
            Face::Ui,
            12.,
            description.x,
            b.cy(),
            &note,
            pal.muted,
            description.w,
        );
    }
}
