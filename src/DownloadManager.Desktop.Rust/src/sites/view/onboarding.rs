use super::*;

impl Ui<'_, '_> {
    pub(super) fn kind_cards(&mut self, s: &mut Sites, body: Rect) {
        let pal = self.pal;
        self.p.text(
            Face::Semibold,
            13.,
            body.x,
            body.y + 11.,
            "What kind of place is it?",
            pal.text,
            body.w,
        );
        let cols = (((body.w + 10.) / 150.).floor() as usize).clamp(1, 4);
        let stride = (body.w + 10.) / cols as f32;
        let reserve = if s.notice.is_empty() && s.pending.is_none() {
            0.
        } else {
            32.
        };
        let n = page_size(body.h - 22. - reserve, 115.) * cols;
        s.last_page = s.kinds.len().saturating_sub(1) / n;
        s.page = s.page.min(s.last_page);
        let start = s.page * n;
        // Cards open immediately; Next opens the highlighted first card.
        if start < s.kinds.len() {
            self.btn(
                r(body.right() - 133., body.bottom() + 26., 54., 31.),
                &format!("kind:{start}"),
                "Next",
                true,
            );
        }
        for (i, k) in s.kinds.iter().skip(start).take(n).enumerate() {
            let tile = r(
                body.x + (i % cols) as f32 * stride,
                body.y + 32. + (i / cols) as f32 * 115.,
                stride - 10.,
                105.,
            );
            let kind = text(k, "kind");
            let description = match kind {
                "sftp" => ["A server you sign in to", "with SSH"],
                "ftp" => ["Older servers, with or", "without TLS"],
                "webdav" => ["Nextcloud, ownCloud,", "Synology"],
                "drive" | "onedrive" | "dropbox" => ["Signs in through your", "browser"],
                "s3" | "b2" => ["Access key and bucket", ""],
                _ => [text(k, "note"), ""],
            };
            let fill = if pal.dark { [41; 3] } else { pal.field };
            self.p
                .frame(tile, 7., fill, if i == 0 { pal.accent } else { pal.line });
            let x = tile.x + 12.;
            let w = tile.w - 22.;
            if matches!(kind, "drive" | "onedrive" | "dropbox") {
                self.p
                    .text(Face::Ui, 17., x, tile.y + 22., "☁", pal.text, w);
            } else {
                for dy in [15., 23.] {
                    self.p
                        .frame(r(x + 2., tile.y + dy, 13., 7.), 1.5, pal.field, pal.muted);
                    self.p.fill(r(x + 4., tile.y + dy + 2., 3., 3.), pal.accent);
                }
            }
            self.p.text(
                Face::Semibold,
                13.,
                x,
                tile.y + 49.,
                text(k, "title"),
                pal.text,
                w,
            );
            for (line, desc) in description.iter().enumerate() {
                self.p.text(
                    Face::Ui,
                    12.,
                    x,
                    tile.y + 69. + 16. * line as f32,
                    desc,
                    pal.muted,
                    w,
                );
            }
            self.hit(tile, &format!("kind:{}", start + i));
        }
    }

    // Layout uses original field indices so editor state and choice actions
    // survive changes to available width, authentication and advanced options.
    pub(super) fn form_slots(&mut self, s: &mut Sites, body: Rect) -> Vec<(usize, Rect)> {
        let mut fields = s.form_indices();
        let key = |i: usize| s.fields[i].key.as_str();
        if s.advanced {
            fields.sort_by_key(|&i| match key(i) {
                "name" => 1,
                "port" => 2,
                _ if s.fields[i].advanced() => 3,
                _ => 0,
            });
        }
        let mut rows = Vec::new();
        let mut iter = fields.into_iter().peekable();
        while let Some(i) = iter.next() {
            let split = match (key(i), iter.peek().map(|&j| key(j))) {
                ("host", Some("user")) => 0.69,
                ("name", Some("port")) => 0.82,
                ("downLimit", Some("upLimit")) => 0.5,
                _ => 0.,
            };
            let second = if split > 0. && body.w >= 440. {
                iter.next()
            } else {
                None
            };
            rows.push((i, second, split));
        }
        let n = page_size(body.h - 98., 62.);
        s.last_page = rows.len().saturating_sub(1) / n;
        s.page = s.page.min(s.last_page);
        let shown = &rows[s.page * n..rows.len().min((s.page + 1) * n)];
        let basic = shown
            .iter()
            .take_while(|&&(i, _, _)| !s.advanced || (key(i) != "name" && !s.fields[i].advanced()))
            .count();
        let y = body.y + basic as f32 * 62.;
        let frame = r(body.x, y, body.w, 35. + (shown.len() - basic) as f32 * 62.);
        let pal = self.pal;
        self.p.frame(
            frame,
            7.,
            if pal.dark { [41; 3] } else { pal.pane },
            pal.line,
        );
        let toggle = r(frame.x, frame.y, frame.w, 35.);
        self.p.text(
            Face::Semibold,
            13.,
            toggle.x + 12.,
            toggle.cy(),
            if s.advanced {
                "⌄ Advanced"
            } else {
                "› Advanced"
            },
            pal.text,
            toggle.w - 24.,
        );
        self.hit(toggle, "advanced");
        let mut slots = Vec::new();
        for (row, &(first, second, split)) in shown.iter().enumerate() {
            let advanced = row >= basic;
            let inset = if advanced { 12. } else { 0. };
            let y = body.y + row as f32 * 62. + if advanced { 35. } else { 0. };
            let mut slot = r(body.x + inset, y, body.w - 2. * inset, 51.);
            let right = slot.right();
            if second.is_some() {
                slot.w = ((slot.w - 10.) * split).round();
            }
            slots.push((first, slot));
            if let Some(index) = second {
                let x = slot.right() + 10.;
                slots.push((index, r(x, y, right - x, 51.)));
            }
        }
        slots
    }

    pub(super) fn onboarding_footer(&mut self, s: &Sites, inner: Rect, y: f32) {
        let pal = self.pal;
        let notice = if s.pending.is_some() {
            "Working…"
        } else {
            &s.notice
        };
        let status = r(inner.x, y - 49., inner.w, 32.);
        if notice.starts_with("It works.") {
            let (bg, ink) = if pal.dark {
                ([30, 44, 30], [123, 222, 137])
            } else {
                ([225, 246, 228], [23, 102, 39])
            };
            self.p.frame(status, 5., bg, pal.line);
            self.label(status.inset(6.), &format!("✓ {notice}"), ink);
        } else {
            self.label(status, notice, pal.muted);
        }
        let mut left = inner.x;
        let mut right = inner.right() - 72.;
        if s.dialog == Dialog::Form {
            if !has(&s.kind, "signIn") {
                self.btn(r(left, y, 50., 31.), "test", "Test", false);
                left += 57.;
            }
            if !s.editing {
                right -= 64.;
                self.btn(r(right, y, 57., 31.), "back", "Back", false);
            }
            if s.save_anyway() {
                self.btn(
                    r(right - 111., y, 104., 31.),
                    "saveAnyway",
                    "Save anyway",
                    true,
                );
            } else {
                self.btn(r(right - 63., y, 56., 31.), "save", "Save", true);
            }
        }
        if s.last_page > 0 {
            self.btn(
                r(left, y, 30., 31.),
                if s.page > 0 { "prev" } else { "" },
                "‹",
                false,
            );
            self.p.text_center(
                Face::Ui,
                12.,
                r(left + 30., y, 42., 31.),
                &format!("{}/{}", s.page + 1, s.last_page + 1),
                pal.muted,
            );
            self.btn(
                r(left + 72., y, 30., 31.),
                if s.page < s.last_page { "forward" } else { "" },
                "›",
                false,
            );
        }
        self.active = true;
        self.btn(
            r(inner.right() - 65., y, 65., 31.),
            "cancel",
            "Cancel",
            false,
        );
    }
}
