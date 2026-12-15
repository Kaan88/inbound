use super::*;

// The name column takes the remaining space. Batch commands live at its
// trailing edge so the numerical columns stay aligned across all three tabs.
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
        mut b: Rect,
        row: &str,
        arg: &str,
        actions: &[(&str, &str)],
    ) -> Rect {
        let widths: Vec<_> = actions
            .iter()
            .map(|(_, label)| self.p.measure(Face::Ui, 12., label).ceil() + 19.)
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
            self.btn(r(b.right() + 4., b.y, width - 4., b.h), &id, label, false);
        }
        b
    }

    pub(super) fn chips(&mut self, b: Rect, buttons: [(&str, &str, bool); 3]) {
        let pal = self.pal;
        let widths = buttons.map(|(_, label, on)| {
            self.p
                .measure(if on { Face::Semibold } else { Face::Ui }, 12., label)
                + 22.
        });
        let scale = ((b.w - 14.) / widths.iter().sum::<f32>()).clamp(0., 1.);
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
            x = chip.right() + 7.;
        }
    }

    pub(super) fn badge(&mut self, b: Rect, label: &str) {
        let pal = self.pal;
        let (fill, line, ink) = match label {
            "Newer" => (pal.accent, pal.accent, pal.on_accent),
            "Local only" | "Older here" | "Different" | "Newer here" | "Older" => {
                (pal.field, pal.warn, pal.warn)
            }
            _ => (pal.field, pal.line, pal.muted),
        };
        let width = (self.p.measure(Face::Ui, 11., label) + 18.).min(b.w);
        let chip = r(b.x + 2., b.cy() - 10.5, width, 21.);
        self.p.frame(chip, 10.5, fill, line);
        let clip = self.p.clip(chip);
        self.p.text_center(Face::Ui, 11., chip, label, ink);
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
            if matches!(i, 1 | 3 | 4) {
                self.right_text(cell, label, pal.muted);
            } else {
                self.p
                    .text(Face::Ui, 12., cell.x, cell.cy(), label, pal.muted, cell.w);
            }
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
        let route = s.batch_route(t, false);
        let picked = rows(t, "picked")
            .first()
            .and_then(Value::as_str)
            .filter(|v| !v.is_empty());
        let target = match picked {
            Some(first) if num(t, "pickedCount") > 1 => {
                format!("{first} and {} more", num(t, "pickedCount") - 1)
            }
            Some(first) => first.to_owned(),
            None if num(t, "files") > 1 => format!("{} files", num(t, "files")),
            None => route.clone(),
        };
        let actions = transfer::actions(t);
        let mut title = column(b, 0);
        title.w -= actions.len() as f32 * 65.;
        let mut caption = format!("{verb} {target}");
        if target != route {
            caption.push_str(&format!("  ·  {route}"));
        }
        self.p.fill(r(b.x, b.bottom() - 1., b.w, 1.), pal.page);
        let arrow = if detail { "⌄" } else { "›" };
        self.p
            .text(Face::Ui, 12., title.x + 3., b.cy(), arrow, pal.muted, 14.);
        self.p.text(
            Face::Semibold,
            12.,
            title.x + 19.,
            b.cy(),
            &caption,
            pal.text,
            title.w - 22.,
        );
        self.hit(title, &format!("batch:get:{id}"));
        for (j, (op, label)) in actions.into_iter().enumerate() {
            self.btn(
                r(title.right() + j as f32 * 65., b.y + 4., 61., 23.),
                &format!("batch:{op}:{id}"),
                label,
                false,
            );
        }
        self.right_text(column(b, 1), &size(num(t, "bytes")), pal.text);
        let status = column(b, 2);
        let total = num(t, "bytes").saturating_sub(num(t, "bytesSetAside"));
        let moving = state == "running" && t["retryAt"].is_null();
        let progress = (num(t, "bytesDone") as f64 / total.max(1) as f64).clamp(0., 1.) as f32;
        let (label, color) = match state {
            "running" if !moving => ("Retrying".into(), pal.warn),
            "running" => {
                let label = if total > 0 {
                    format!("{active} {:.1}%", progress * 100.)
                } else {
                    active.into()
                };
                (
                    label,
                    if verb == "Upload" && pal.dark {
                        [255, 151, 66]
                    } else {
                        pal.accent
                    },
                )
            }
            "paused" if t["waitsForSchedule"] == true => ("Waiting for schedule".into(), pal.muted),
            "paused" => ("Paused".into(), pal.warn),
            "failed" => (
                "Failed".into(),
                if pal.dark {
                    [255, 128, 120]
                } else {
                    [196, 43, 28]
                },
            ),
            "done" => ("Done".into(), pal.text),
            "canceled" => ("Canceled".into(), pal.muted),
            _ => (state.to_owned(), pal.muted),
        };
        let bar = moving && total > 0;
        self.p.text(
            Face::Ui,
            12.,
            status.x,
            b.cy() - if bar { 4. } else { 0. },
            &label,
            color,
            status.w,
        );
        if bar {
            let track = r(status.x, b.y + 22., status.w, 5.);
            self.p.fill(track, pal.line);
            self.p
                .fill(r(track.x, track.y, track.w * progress, track.h), pal.accent);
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
                &format!("{}/s", size(num(t, "speed"))),
                pal.text,
            );
        }
        let mut description = column(b, 5);
        description.w = self
            .activity_buttons(
                r(description.x, b.y + 4., description.w, 23.),
                "batch",
                id,
                &s.activity_actions(t, None),
            )
            .w;
        let note = ["firstFailedError", "message", "retryReason"]
            .into_iter()
            .map(|k| text(t, k))
            .find(|v| !v.is_empty());
        let info = match note {
            Some(reason) => reason.to_owned(),
            None => s.batch_route(t, true),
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
}
