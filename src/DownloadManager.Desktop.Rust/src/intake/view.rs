use super::*;
use mdshared_ui::glyph;

fn size(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KB", "MB", "GB", "TB"] {
        if v < 1024. || unit == "TB" {
            let s = if v < 10. {
                format!("{v:.2}")
            } else {
                format!("{v:.1}")
            };
            return format!("{} {unit}", s.trim_end_matches('0').trim_end_matches('.'));
        }
        v /= 1024.;
    }
    unreachable!()
}
fn count(n: usize, unit: &str) -> String {
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}
fn tree_height(g: &Group) -> usize {
    if g.enabled && g.open && !g.rows.is_empty() {
        33 + 24 * g.rows.len().min(5)
    } else {
        0
    }
}
fn group_height(g: &Group, container: bool) -> usize {
    if container {
        return 31 * (1 + g.rows.len());
    }
    let tree = tree_height(g);
    58 + if tree == 0 { 0 } else { tree + 32 }
}
struct Form<'a, 'p> {
    p: &'a mut Painter<'p>,
    pal: Palette,
    hit: &'a mut dyn FnMut(Rect, &str),
    locked: bool,
    sheet: bool,
    viewport: Rect,
}
impl Form<'_, '_> {
    fn target(&mut self, r: Rect, id: &str) {
        if id.is_empty()
            || self.locked
                && !matches!(
                    id,
                    "intake.cancel"
                        | "intake.stop"
                        | "intake.up"
                        | "intake.down"
                        | "intake.next"
                        | "intake.first"
                        | "intake.last"
                )
        {
            return;
        }
        let y = r.y.max(self.viewport.y);
        let h = r.bottom().min(self.viewport.bottom()) - y;
        if h > 0. && r.w > 0. {
            (self.hit)(Rect::new(r.x, y, r.w, h), id)
        }
    }
    fn label(&mut self, r: Rect, s: &str) {
        self.p
            .text(Face::Ui, 12., r.x, r.cy(), s, self.pal.muted, r.w.max(0.));
    }
    fn right(&mut self, r: Rect, s: &str) {
        let clip = self.p.clip(r);
        self.p
            .text_right(Face::Ui, 12., r.x + r.w, r.cy(), s, self.pal.muted);
        self.p.restore(clip)
    }
    fn button(&mut self, r: Rect, id: &str, s: &str, primary: bool) {
        let enabled = !id.is_empty()
            && (!self.locked
                || matches!(
                    id,
                    "intake.cancel"
                        | "intake.stop"
                        | "intake.up"
                        | "intake.down"
                        | "intake.next"
                        | "intake.first"
                        | "intake.last"
                ));
        let pal = self.pal;
        if primary && enabled {
            self.p.rbox(r, 6., pal.accent)
        } else {
            self.p.frame(r, 6., pal.pane, pal.line)
        }
        let clip = self.p.clip(r.inset(2.));
        let mut caption = r;
        if self.sheet {
            caption.y -= 0.75;
        }
        self.p.text_center(
            if self.sheet && (primary || r.h <= 26.) {
                Face::Semibold
            } else {
                Face::Ui
            },
            if r.h <= 26. {
                12.
            } else if self.sheet {
                12.5
            } else {
                13.
            },
            caption,
            s,
            if !enabled {
                pal.faint
            } else if primary {
                pal.on_accent
            } else {
                pal.text
            },
        );
        self.p.restore(clip);
        self.target(r, id)
    }
    fn link(&mut self, r: Rect, id: &str, s: &str) {
        self.p.text(
            Face::Ui,
            12.,
            r.x,
            r.cy(),
            s,
            if id.is_empty() || self.locked {
                self.pal.faint
            } else {
                self.pal.accent
            },
            r.w,
        );
        self.target(r, id)
    }
    fn select(&mut self, r: Rect, id: &str, s: &str) {
        self.p.frame(r, 6., self.pal.field, self.pal.line);
        self.p.text(
            Face::Ui,
            if r.h == 26. { 12. } else { 12.5 },
            r.x + 14.,
            r.cy(),
            s,
            self.pal.text,
            (r.w - 34.).max(0.),
        );
        if !id.is_empty() {
            self.p
                .icon(glyph::DOWN, 14., r.right() - 9., r.cy(), self.pal.text);
            self.target(r, id);
        }
    }
    fn chip(&mut self, r: Rect, s: &str, accent: bool) {
        if accent {
            self.p.rbox(r, 10., self.pal.accent)
        } else {
            self.p.frame(r, 10., self.pal.pane, self.pal.line)
        }
        self.p.text_center(
            Face::Ui,
            11.,
            r,
            s,
            if accent {
                self.pal.on_accent
            } else {
                self.pal.muted
            },
        );
    }
    fn check(&mut self, r: Rect, id: &str, on: bool, mixed: bool) {
        let b = Rect::new(r.x, r.cy() - 6.5, 13., 13.);
        if on {
            self.p.rbox(b, 2., [0, 117, 255]);
            if mixed {
                self.p.fill(Rect::new(b.x + 3., b.y + 6., 7., 1.), [255; 3]);
            } else {
                self.p.icon(glyph::CHECK, 14., b.cx(), b.cy(), [255; 3]);
            }
        } else {
            self.p.frame(
                b,
                2.,
                if id.is_empty() {
                    self.pal.faint
                } else {
                    [255; 3]
                },
                self.pal.faint,
            );
        }
        self.target(r, id)
    }
    fn editors(&mut self, e: &mut Editors, source: Option<Rect>, dest: Rect, placeholder: &str) {
        e.caret = None;
        let pal = self.pal;
        if let Some(r) = source {
            let focused = e.focus_source && !self.locked;
            self.p.frame(
                r,
                6.,
                pal.field,
                if focused && e.source.text() != e.reviewed {
                    pal.accent
                } else {
                    pal.line
                },
            );
            e.area = Area::new(
                Rect::new(r.x + 11., r.y + 9., r.w - 22., r.h - 18.),
                Face::Ui,
                12.5,
                self.p.scale,
            );
            // A newly pasted tracker URL must not be painted even for the
            // single frame before inspection. Keep the draft in the editor.
            if e.source.text() != e.reviewed
                && e.source.text().lines().any(|line| {
                    let s = line.trim();
                    s.contains("://")
                        || (s.contains('&') && !public_magnet(s))
                        || (s.contains('?') && !s.starts_with("magnet:?xt=") && !public_magnet(s))
                })
            {
                self.label(
                    e.area.rect,
                    "Private input hidden · Inspect to review, or select all to replace.",
                );
            } else {
                let caret = e.source.draw(
                    self.p,
                    e.area,
                    &AreaColors::from_palette(&pal),
                    focused,
                    true,
                );
                if focused {
                    e.caret = caret
                }
                e.source.draw_bars(self.p, &pal, e.area, true);
            }
        }
        e.bounds = dest;
        let focused = !e.focus_source && !self.locked;
        self.p.frame(
            dest,
            6.,
            pal.field,
            if focused && !e.dest.text().is_empty() {
                pal.accent
            } else {
                pal.line
            },
        );
        if let Some(clear) = e.dest.clear_rect(dest) {
            self.p.text_center(Face::Ui, 15., clear, "×", pal.muted)
        }
        let r = e.dest.text_rect(dest);
        let face = e.dest.face();
        // Keep actual input metrics in sync with the field's hit testing.
        let font_size = if source.is_some() && e.dest.text().is_empty() && !focused {
            12.5
        } else {
            field::TEXT
        };
        let caret = e.dest.field_mut().draw_with_caret(
            self.p,
            r,
            face,
            font_size,
            &FieldColors {
                text: pal.text,
                placeholder: pal.faint,
                selection: pal.selection,
                caret: pal.text,
            },
            placeholder,
            focused,
            true,
        );
        if focused {
            e.caret = Some(caret)
        }
    }
    fn package(&mut self, r: Rect, g: &Group, i: usize) {
        let row = |j: usize| Rect::new(r.x, r.y + 31. * j as f32, r.w, 31.);
        let head = row(0);
        self.p.fill(head, self.pal.bar);
        let id = format!("intake.group.{i}");
        self.check(
            Rect::new(r.x + 12., r.y, r.w - 24., 31.),
            if g.enabled { &id } else { "" },
            g.chosen(),
            !g.all(),
        );
        self.p.text(
            Face::Semibold,
            12.5,
            r.x + 42.,
            head.cy() - 0.25,
            &g.name,
            self.pal.text,
            r.w - 144.,
        );
        self.right(
            Rect::new(r.x + r.w - 100., r.y, 92., 31.),
            &count(g.rows.len(), "link"),
        );
        let rule = if self.pal.dark {
            [47; 3]
        } else {
            self.pal.line
        };
        self.p
            .fill(Rect::new(head.x, head.bottom() - 0.5, head.w, 1.), rule);
        let first = ((self.viewport.y - r.y) / 31.).floor().max(0.) as usize;
        for (j, item) in g.rows.iter().enumerate().skip(first.saturating_sub(1)) {
            let line = row(j + 1);
            if line.y >= self.viewport.bottom() {
                break;
            }
            self.p
                .fill(Rect::new(line.x, line.bottom() - 0.5, line.w, 1.), rule);
            let id = format!("intake.row.{i}.{j}");
            self.check(
                Rect::new(r.x + 24., line.y, r.w - 32., 31.),
                if item.enabled { &id } else { "" },
                item.selected(),
                false,
            );
            let chip = self.p.measure(Face::Ui, 11., &item.detail) + 18.;
            let text_x = r.x + 42.;
            let available = (r.w - chip - 70.).max(0.);
            let width = self.p.measure(Face::Ui, 12., &item.name).min(available);
            self.p.text(
                Face::Ui,
                12.,
                text_x,
                if item.container_note.is_empty() {
                    line.cy()
                } else {
                    line.y + 8.
                },
                &item.name,
                if item.enabled {
                    self.pal.text
                } else {
                    self.pal.muted
                },
                available,
            );
            if !item.container_note.is_empty() {
                self.label(
                    Rect::new(text_x, line.y + 16., available, 14.),
                    &item.container_note,
                );
            } else if let Some(bytes) = item.size {
                self.label(
                    Rect::new(text_x + width, line.y, available - width, 31.),
                    &format!(" · The container says {}.", size(bytes)),
                );
            }
            self.chip(
                Rect::new(r.x + r.w - chip - 8., line.y + 5., chip, 21.),
                &item.detail,
                item.detail == "Hoster through TorBox",
            );
        }
    }
    fn torrent(
        &mut self,
        r: Rect,
        g: &Group,
        i: usize,
        can_route: bool,
        managed: bool,
        current: bool,
    ) {
        let id = |op: &str| format!("intake.{op}.{i}");
        let x = r.x;
        let y = r.y;
        let right = x + r.w;
        let route = id("route");
        self.select(
            Rect::new(right - 81., y, 81., 26.),
            if can_route { &route } else { "" },
            if g.provider {
                "TorBox"
            } else if managed {
                "Server"
            } else {
                "This PC"
            },
        );
        let mut end = right - 89.;
        if !g.cache.is_empty() {
            let width = self.p.measure(Face::Ui, 11., &g.cache) + 21.;
            self.chip(
                Rect::new(end - width, y + 2., width, 21.),
                &g.cache,
                g.cache == "Cached on TorBox",
            );
            end -= width + 8.;
        }
        let group = id("group");
        self.check(
            Rect::new(x + 4., y, end - x - 4., 26.),
            if g.enabled { &group } else { "" },
            g.chosen(),
            !g.all(),
        );
        // The toolkit's heaviest face is semibold; match the bold title's advance.
        self.p.text(
            Face::Semibold,
            13.5,
            x + 28.,
            y + 12.,
            &g.name,
            self.pal.text,
            (end - x - 28.).max(0.),
        );
        let detail = Rect::new(x, y + 32., r.w, 20.);
        if !g.enabled {
            if let Some(id) = g.listed.filter(|_| current) {
                self.label(Rect::new(x, detail.y, r.w - 100., detail.h), &g.status);
                self.link(
                    Rect::new(right - 90., detail.y, 90., detail.h),
                    &format!("intake.show.{id}"),
                    "Show in list",
                );
            } else {
                self.label(detail, &g.status);
            }
            return;
        }
        if g.rows.is_empty() {
            self.check(detail, &id("ask"), g.ask, false);
            self.label(
                Rect::new(x + 22., detail.y, r.w - 22., 20.),
                "Magnet · Ask when files are ready",
            );
            return;
        }
        let total = g
            .rows
            .iter()
            .filter_map(|item| item.size)
            .fold(0, u64::saturating_add);
        let kind = if magnet(&g.input) {
            "Magnet"
        } else {
            ".torrent file"
        };
        let summary = format!(
            "{kind} · {} · {} — ",
            size(total),
            count(g.rows.len(), "file")
        );
        self.label(detail, &summary);
        let link_x = x + self.p.measure(Face::Ui, 12., &summary);
        self.link(
            Rect::new(link_x, detail.y, 96., 20.),
            &id("expand"),
            if g.open {
                "Hide files"
            } else {
                "Choose files…"
            },
        );
        if !g.open {
            return;
        }
        let tree = Rect::new(x, y + 58., r.w, tree_height(g) as f32);
        self.p.frame(tree, 8., self.pal.page, self.pal.line);
        let toggle = Rect::new(x + 4., tree.y + 5., 20., 22.);
        self.p
            .icon(glyph::DOWN, 12., toggle.cx(), toggle.cy(), self.pal.text);
        self.target(toggle, &id("expand"));
        self.check(
            Rect::new(x + 30.375, tree.y + 7., r.w - 40., 19.),
            &group,
            g.chosen(),
            !g.all(),
        );
        let folder = Rect::new(x + 57., tree.y + 12., 12., 11.);
        self.p
            .rbox(Rect::new(folder.x, folder.y, 6., 4.), 1., self.pal.folder);
        self.p.rbox(
            Rect::new(folder.x, folder.y + 1., 12., 10.),
            1.,
            self.pal.folder,
        );
        self.p
            .fill(Rect::new(folder.x, folder.y + 3., 12., 2.), [255, 223, 140]);
        self.p.text(
            Face::Ui,
            12.,
            x + 74.,
            tree.y + 16.,
            &g.name,
            self.pal.text,
            (r.w - 164.).max(0.),
        );
        self.right(Rect::new(right - 90., tree.y + 5., 81., 22.), &size(total));
        for (pos, (j, item)) in g
            .rows
            .iter()
            .enumerate()
            .skip(g.first_file)
            .take(5)
            .enumerate()
        {
            let top = tree.y + 29. + pos as f32 * 24.;
            let rid = format!("intake.row.{i}.{j}");
            self.check(
                Rect::new(x + 35., top, r.w - 110., 21.),
                if item.enabled { &rid } else { "" },
                item.selected(),
                false,
            );
            let paper = if self.pal.dark {
                [226, 219, 237]
            } else {
                self.pal.muted
            };
            self.p
                .rbox(Rect::new(x + 63., top + 5., 9., 12.), 1., paper);
            for offset in [10., 13.] {
                self.p
                    .fill(Rect::new(x + 65., top + offset, 5., 1.), self.pal.page);
            }
            self.p.text(
                Face::Ui,
                12.,
                x + 79.,
                top + 10.,
                &item.name,
                if item.enabled {
                    self.pal.text
                } else {
                    self.pal.faint
                },
                (r.w - 236.).max(0.),
            );
            if let Some(bytes) = item.size {
                self.right(Rect::new(right - 150., top, 77., 21.), &size(bytes))
            }
            let chip = Rect::new(right - 65., top, 56., 21.);
            self.p.frame(chip, 10., self.pal.page, self.pal.line);
            self.p.text_center(
                Face::Ui,
                11.,
                chip,
                if g.provider && item.selected() {
                    "Wanted"
                } else {
                    PRIORITIES[item.effective_priority()]
                },
                self.pal.muted,
            );
            if !g.provider {
                self.target(chip, &format!("intake.priority.{i}.{j}"))
            }
        }
        let bottom = tree.bottom() + 5.;
        self.label(
            Rect::new(x, bottom, (r.w - 152.).max(0.), 22.),
            if g.provider {
                if managed {
                    "TorBox takes the ticked files. Priorities apply on the server only."
                } else {
                    "TorBox takes the ticked files. Priorities apply on This PC only."
                }
            } else {
                "Click a priority to change it."
            },
        );
        if g.rows.len() > 5 {
            if g.first_file > 0 {
                self.link(
                    Rect::new(right - 142., bottom, 24., 22.),
                    &id("previous"),
                    "‹",
                )
            }
            self.right(
                Rect::new(right - 115., bottom, 89., 22.),
                &format!(
                    "{}–{} of {}",
                    g.first_file + 1,
                    g.first_file + 5,
                    g.rows.len()
                ),
            );
            if g.first_file + 5 < g.rows.len() {
                self.link(Rect::new(right - 17., bottom, 17., 22.), &id("more"), "›")
            }
        }
    }
}

impl Intake {
    fn draw_review(&mut self, ui: &mut Form<'_, '_>, bounds: Rect, review: Review) {
        let pal = ui.pal;
        let w = bounds.w.min(640.);
        let h = bounds.h.min(462.);
        let panel = Rect::new(bounds.cx() - w / 2., bounds.cy() - h / 2., w, h);
        let x = panel.x + 20.;
        let y = panel.y;
        let line = |top, height| Rect::new(x, y + top, w - 40., height);
        ui.p.shadow(panel, 10., pal.dark);
        ui.p.frame(panel, 10., pal.popup, pal.popup_line);
        ui.p.text(
            Face::Semibold,
            16.,
            x,
            y + 28.,
            if self.cleanup_sent {
                "Completed .torrent download"
            } else if review == Review::ProviderRemoval {
                "Add to TorBox and remove the original?"
            } else if review == Review::Cleanup {
                "Remove the completed .torrent download?"
            } else if review == Review::Send {
                "Send to JDownloader on the server?"
            } else if self.source_job.is_some() {
                "Inspect the completed download on the server?"
            } else {
                "Send to the selected server for inspection?"
            },
            pal.text,
            w - 40.,
        );
        ui.p.fill(line(51., 1.), pal.line);
        ui.label(
            line(60., 18.),
            if self.managed.is_some() {
                "Selected server"
            } else {
                "Location"
            },
        );
        let server = self.managed.as_deref().unwrap_or("This PC");
        let fits = ui.p.measure(Face::Semibold, 15., server) <= w - 40.;
        ui.p.text(Face::Semibold, 15., x, y + 92., server, pal.text, w - 40.);
        if matches!(review, Review::Cleanup | Review::ProviderRemoval) {
            let Some((_, path)) = &self.source_job else {
                return;
            };
            ui.label(
                line(119., 24.),
                &label(
                    &json!(path.rsplit(['/', '\\']).next()),
                    "Completed torrent download",
                ),
            );
            if self.cleanup_sent {
                let status = if self.pending.is_some() {
                    "Removing copy… Closing won't undo the request."
                } else {
                    &self.notice
                };
                ui.label(line(158., 22.), status);
                if self.pending.is_none()
                    && let Some(listed) = self.listed_source()
                {
                    ui.button(
                        Rect::new(x + w - 310., y + h - 51., 164., 32.),
                        &format!("intake.show.{listed}"),
                        "Show in list",
                        false,
                    );
                }
                ui.button(
                    Rect::new(x + w - 136., y + h - 51., 96., 32.),
                    "intake.cancel",
                    "Close",
                    true,
                );
                return;
            }
            let provider = review == Review::ProviderRemoval;
            if provider {
                ui.label(line(158., 22.), "Send this torrent to TorBox.");
                ui.label(
                    line(184., 22.),
                    "After acceptance, remove the completed download",
                );
                ui.label(
                    line(210., 22.),
                    "and delete its original .torrent file from this PC.",
                );
            } else {
                ui.label(
                    line(158., 22.),
                    "This removes the completed download and deletes its .torrent file.",
                );
                ui.label(
                    line(184., 22.),
                    "The listed torrent and its downloaded files stay.",
                );
                ui.label(
                    line(210., 22.),
                    "If the torrent is no longer listed, nothing will be added or removed.",
                );
            }
            if fits && self.review_problem(review).is_none() && h >= 310. && w >= 455. {
                ui.button(
                    Rect::new(x + w - 310., y + h - 51., 164., 32.),
                    if provider {
                        "intake.add-remove"
                    } else {
                        "intake.remove-copy"
                    },
                    if provider {
                        "Add and delete"
                    } else {
                        "Remove copy"
                    },
                    false,
                );
            } else {
                ui.label(
                    line(h - 86., 22.),
                    "Cannot display the full review. Keep the copy.",
                );
            }
            ui.button(
                Rect::new(x + w - 136., y + h - 51., 96., 32.),
                "intake.keep",
                if provider { "Back" } else { "Keep copy" },
                true,
            );
            return;
        }
        let provider = match review {
            Review::Route(i) => !self.groups[i].provider,
            Review::Inspect => self.groups.iter().any(|g| g.provider),
            _ => false,
        };
        let total = self.review_inputs(review).len();
        let magnets = self
            .review_inputs(review)
            .iter()
            .filter(|s| magnet(s))
            .count();
        let files = total - magnets;
        let summary = if self.container {
            "One link container: its name and complete contents, including any private links or passwords.".into()
        } else if self.source_job.is_some() {
            "One completed .torrent download already on this server. No local file will be uploaded.".into()
        } else {
            format!(
                "{} and {} from this computer.",
                count(magnets, "magnet link"),
                count(files, ".torrent file")
            )
        };
        let card_top = if self.container {
            let purpose = if review == Review::Send {
                "The server will hand the file to JDownloader. Confirm there to complete the handoff. The links stay in JDownloader."
            } else {
                "The server will read the file for a preview. Adding links is a separate step."
            };
            let mut top = 108.;
            for paragraph in [summary.as_str(), purpose] {
                for row in crate::updates::wrap(ui.p, paragraph, 12., w - 40.) {
                    ui.label(line(top, 16.), &row);
                    top += 16.;
                }
                top += 5.;
            }
            top
        } else {
            ui.label(line(108., 21.), &summary);
            ui.label(
                line(129., 21.),
                "Full magnet links and file contents may include private trackers and passkeys.",
            );
            ui.label(
                line(150., 21.),
                if provider {
                    "The server may also ask TorBox to check its cache. Adding is a separate step."
                } else {
                    "The server will inspect these inputs. Adding downloads is a separate step."
                },
            );
            180.
        };
        let full_review = !self.container || (w >= 310. && card_top + 34. <= h - 79.);
        let card = line(
            card_top,
            if self.container {
                (h - 79. - card_top).max(0.)
            } else {
                h - 290.
            },
        );
        ui.p.frame(card, 7., pal.field, pal.line);
        self.page = ((card.h - 8.) / 26.).floor().max(1.) as usize;
        self.max_scroll = total.saturating_sub(self.page);
        self.scroll = self.scroll.min(self.max_scroll);
        for (i, input) in self
            .review_inputs(review)
            .iter()
            .enumerate()
            .skip(self.scroll)
            .take(self.page)
        {
            let item = if magnet(input) {
                if public_magnet(input) {
                    "Magnet link"
                } else {
                    "Private magnet link · details hidden"
                }
            } else {
                input
            };
            ui.label(
                line(card_top + 4. + (i - self.scroll) as f32 * 26., 26.).inset(6.),
                &format!("{}. {item}", i + 1),
            );
        }
        if self.max_scroll > 0 {
            ui.button(
                Rect::new(x, y + h - 104., 80., 25.),
                if self.scroll > 0 { "intake.up" } else { "" },
                "Previous",
                false,
            );
            ui.button(
                Rect::new(x + 88., y + h - 104., 60., 25.),
                if self.scroll < self.max_scroll {
                    "intake.down"
                } else {
                    ""
                },
                "Next",
                false,
            );
            ui.right(
                line(h - 104., 25.),
                &format!(
                    "{}–{} of {total}",
                    self.scroll + 1,
                    (self.scroll + self.page).min(total)
                ),
            );
        }
        ui.p.fill(line(h - 70., 1.), pal.line);
        let problem = self
            .review_problem(review)
            .or((!fits)
                .then_some("The server name is too long to display. Shorten it before sending."))
            .or((!full_review).then_some("Enlarge the window to review what will be sent."));
        if let Some(problem) = problem {
            ui.label(Rect::new(x, y + h - 55., w - 150., 32.), problem);
        } else {
            ui.button(
                Rect::new(x + w - 310., y + h - 51., 164., 32.),
                "intake.confirm",
                if review == Review::Send {
                    "Send to JDownloader"
                } else if self.source_job.is_some() {
                    "Inspect on server"
                } else if files > 0 {
                    "Upload and inspect"
                } else {
                    "Send and inspect"
                },
                true,
            );
        }
        ui.button(
            Rect::new(x + w - 136., y + h - 51., 96., 32.),
            if review == Review::Send {
                "intake.keep"
            } else {
                "intake.cancel"
            },
            if review == Review::Send {
                "Back"
            } else {
                "Cancel"
            },
            false,
        );
    }
    pub(super) fn busy(&self) -> bool {
        self.pending.is_some_and(|(kind, _)| kind != SPACE)
            || self.finished
            || !self.reads.is_empty()
            || !self.writes.is_empty()
    }
    pub(super) fn space_summary(&self) -> Option<(String, String)> {
        let mut folders = BTreeMap::<&str, (u64, Option<u64>, bool)>::new();
        for g in self.groups.iter().filter(|g| g.chosen() && !g.provider) {
            let path = self.destination().unwrap_or(&g.category);
            let (wanted, free, temporary) = folders.entry(path).or_insert((0_u64, None, false));
            *wanted = wanted.saturating_add(g.bytes());
            *free = match (*free, g.free) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            };
            *temporary |= g.inside_container;
        }
        let (&path, &(wanted, free, temporary)) =
            folders
                .iter()
                .max_by_key(|(_, (wanted, free, temporary))| {
                    (
                        free.is_some_and(|n| n < *wanted),
                        *temporary,
                        free.is_none(),
                    )
                })?;
        let msg = match free {
            Some(n) if n < wanted => format!(
                "Not enough space · {} free, {} selected",
                size(n),
                size(wanted)
            ),
            _ if temporary => "Not on a mounted volume · files can be lost".into(),
            Some(n) => format!("{} free", size(n)),
            None if self.space_dirty || matches!(self.pending, Some((SPACE, _))) => {
                "Checking space…".into()
            }
            None => "Free space unknown".into(),
        };
        let description = if folders.len() > 1 {
            format!("{} destinations · {path}", folders.len())
        } else if path.is_empty() {
            "Torrents use the download folders configured in Options.".into()
        } else {
            format!("Torrents go to {path}.")
        };
        Some((description, msg))
    }
    pub fn draw(
        &mut self,
        p: &mut Painter<'_>,
        bounds: Rect,
        dark: bool,
        hit: &mut dyn FnMut(Rect, &str),
    ) {
        if !self.visible {
            return;
        }
        let c = self.container;
        let width = bounds.w.min(if c { 760. } else { 720. });
        // The handoff hint occupies two 12px lines at 1.45 line height.
        let hint_line = 12. * 1.45;
        let handoff_h = 24. + 2. * hint_line + 6. + 26.;
        // Two textarea lines at 1.45 spacing and one 12px hint line.
        let source_h = 18. + 2. * 12.5 * 1.45;
        let torrent_h = 709. + source_h + hint_line;
        let h = bounds.h.min(if c { 610. + handoff_h } else { torrent_h });
        let panel = Rect::new(bounds.cx() - width / 2., bounds.cy() - h / 2., width, h);
        let pal = if dark {
            Palette {
                page: [24; 3],
                pane: [41; 3],
                bar: [38; 3],
                popup_line: [68; 3],
                accent: [74, 163, 240],
                muted: if c { [175; 3] } else { [163; 3] },
                text: if c { [240; 3] } else { [230; 3] },
                ..DARK
            }
        } else {
            LIGHT
        };
        let mut ui = Form {
            p,
            pal,
            hit,
            locked: self.busy() || (c && self.finished),
            sheet: self.review.is_none() && !self.cleanup_sent,
            viewport: bounds,
        };
        if self.cleanup_sent {
            self.draw_review(&mut ui, bounds, Review::Cleanup);
            return;
        }
        if let Some(review) = self.review {
            self.draw_review(&mut ui, bounds, review);
            return;
        }
        let x = panel.x + 19.;
        let w = width - 38.;
        let y = panel.y;
        let rect = |left, top, width, height| Rect::new(x + left, y + top, width, height);
        let line = |top, height| rect(0., top, w, height);
        let clip = ui.p.clip(bounds);
        for spread in [52., 38., 26., 16., 9., 3.] {
            let mut shadow = panel.inset(-spread);
            shadow.y += 20.;
            ui.p.rbox_a(shadow, 10. + spread, [0; 3], 0.05);
        }
        ui.p.frame(panel, 10., pal.popup, pal.popup_line);
        ui.p.fill(rect(-18., 55., width - 2., 1.), pal.line);
        ui.p.text(
            Face::Semibold,
            16.,
            x,
            y + 27.5,
            if c {
                "Import Link Container"
            } else {
                "Add torrents"
            },
            pal.text,
            w - 190.,
        );
        let close = rect(w - 30., 15., 30., 26.);
        ui.p.icon(glyph::CLOSE, 15., close.cx(), close.cy(), pal.text);
        ui.target(close, "intake.cancel");
        if let Some(name) = &self.managed {
            ui.label(rect(188., 15., w - 326., 26.), &format!("Server: {name}"));
        }
        if self.source_job.is_none() && (self.managed.is_none() || self.uploads) {
            ui.link(rect(w - 133., 15., 92., 26.), "intake.pick", "Choose file…");
        }
        let n = self.chosen();
        let top = if c { 166. } else { 135. + source_h };
        let compact = h < if c { 590. } else { 606. };
        let bottom = h - if c {
            if compact { 215. } else { 208. + handoff_h }
        } else if compact {
            204.
        } else {
            257. + hint_line
        };
        let card = line(top, (bottom - top).max(34.));
        let padding = if c { 1 } else { 12 };
        // The final torrent has no inter-group gap after its detail line.
        let length = self
            .groups
            .iter()
            .map(|g| group_height(g, c))
            .sum::<usize>()
            + if c { 2 } else { 16 };
        self.page = (card.h as usize).saturating_sub(31).max(1);
        self.max_scroll = length.saturating_sub(card.h as usize);
        self.scroll = self.scroll.min(self.max_scroll);
        let page_after_selection = c && self.max_scroll > 0 && w >= 450.;
        let jumps = page_after_selection && w >= 560. && self.max_scroll > 4 * self.page;
        let page_left = if jumps {
            218.
        } else if page_after_selection {
            168.
        } else {
            w - 50.
        };
        let summary_right = w - if self.max_scroll > 0 && !page_after_selection {
            54.
        } else {
            0.
        };
        let source = if c {
            let name = self.path.rsplit(['\\', '/']).next().unwrap_or_default();
            let format = name
                .rsplit_once('.')
                .map(|(_, ext)| ext.to_ascii_uppercase())
                .unwrap_or_default();
            let total = self.groups.iter().map(|g| g.rows.len()).sum::<usize>();
            let refused = self
                .groups
                .iter()
                .flat_map(|g| &g.rows)
                .filter(|r| !r.enabled)
                .count();
            let expiry = if self.expired() {
                " Preview expired. Read the file again.".into()
            } else if let Some(time) = self.expires.get(11..16) {
                format!(
                    " These stay ready until {time}. After that, the file has to be read again."
                )
            } else {
                String::new()
            };
            let summary = if self.link_limit_exceeded && total > 0 {
                format!(
                    "Link limit reached. Only the first {total} links were read.{expiry} {name}"
                )
            } else if self.preview.is_none() && total == 0 {
                format!("File: {name}")
            } else {
                format!("Read {name} ({format}): {}.{expiry}", count(total, "link"))
            };
            ui.label(line(72., 16.), &summary);
            let about = if let Some((first, rest)) = self.container_notes.split_first() {
                if rest.is_empty() {
                    format!("About this file: {first}")
                } else {
                    format!("About this file: {first} (+{} more)", rest.len())
                }
            } else {
                format!("About this file: {}.", count(self.package_count, "package"))
            };
            ui.label(rect(0., 100., w - 92., 16.), &about);
            if self.preview.is_some() {
                ui.label(
                    line(115., 12.),
                    "Adding lets the provider fetch uncached links.",
                );
            }
            ui.link(rect(w - 85., 97., 85., 22.), "intake.read", "Read again");
            ui.button(
                rect(0., 128., 69., 26.),
                if n + refused < total {
                    "intake.all"
                } else {
                    ""
                },
                "Select all",
                false,
            );
            ui.button(
                rect(77., 128., 83., 26.),
                if n > 0 { "intake.none" } else { "" },
                "Select none",
                false,
            );
            if jumps {
                ui.button(
                    rect(168., 129., 48., 24.),
                    if self.scroll > 0 { "intake.first" } else { "" },
                    "First",
                    false,
                );
                ui.button(
                    rect(268., 129., 48., 24.),
                    if self.scroll < self.max_scroll {
                        "intake.last"
                    } else {
                        ""
                    },
                    "Last",
                    false,
                );
            }
            let summary_left = if jumps {
                324.
            } else if page_after_selection {
                224.
            } else {
                166.
            };
            ui.right(
                rect(summary_left, 128., summary_right - summary_left, 26.),
                &format!("{n} of {total} selected. {refused} can't be added."),
            );
            None
        } else {
            ui.label(
                line(72., 16.),
                if self.source_job.is_some() {
                    "Open as Torrent"
                } else {
                    "Paste magnet links or .torrent file paths"
                },
            );
            if self.local || self.can_provider() {
                ui.link(rect(w - 50., 69., 50., 22.), "intake.read", "Inspect");
            }
            if let Some(reason) = self.disabled_reason() {
                let mut end = summary_right;
                if self.can_open_options() {
                    end -= 115.;
                    ui.button(
                        rect(end + 5., 154., 110., 26.),
                        "intake.options",
                        "Open Options",
                        false,
                    );
                }
                ui.label(rect(0., 157., end, 21.), reason);
            } else {
                let all = n > 0 && self.groups.iter().filter(|g| g.enabled).all(Group::all);
                ui.check(
                    rect(4., 157., 88., 21.),
                    if all { "intake.none" } else { "intake.all" },
                    all || n > 0,
                    !all,
                );
                ui.p.text(
                    Face::Ui,
                    12.5,
                    x + 27.,
                    y + top - 21.5,
                    "Select all",
                    pal.text,
                    80.,
                );
                if !all && n > 0 {
                    ui.link(rect(94., 157., 74., 21.), "intake.none", "Select none")
                }
                let known = self
                    .groups
                    .iter()
                    .filter(|g| g.chosen())
                    .map(Group::bytes)
                    .fold(0, u64::saturating_add);
                let bytes = if self.groups.iter().any(|g| g.chosen() && g.rows.is_empty()) {
                    "Size pending".into()
                } else {
                    size(known)
                };
                ui.right(
                    rect(170., 157., summary_right - 170., 21.),
                    &format!("Selected {bytes} in {}", count(n, "torrent")),
                );
            }
            if let Some((_, path)) = &self.source_job {
                ui.label(
                    line(94., 22.),
                    &label(
                        &json!(path.rsplit(['/', '\\']).next()),
                        "Completed download",
                    ),
                );
                let note = if self.finished {
                    self.notice.as_str()
                } else if matches!(self.pending, Some((PROVIDER, _))) {
                    "Waiting for TorBox. Closing won't undo the request."
                } else if self
                    .groups
                    .first()
                    .is_some_and(|g| g.provider_token.is_some())
                {
                    "Adding to TorBox requests deletion of the original .torrent file. Review before sending."
                } else if matches!(self.pending, Some((CLASSIFY, _))) {
                    "Checking the completed download…"
                } else if self.groups.first().is_some_and(|g| g.provider) {
                    "Adding to TorBox leaves the original download and its .torrent file in place."
                } else if !self.local_windows {
                    "Guarded cleanup is unavailable on this target. Add from the Windows PC that holds the file."
                } else if !self.source_guard {
                    "Update the Host to verify the original download before adding or removing it."
                } else if self.listed_source().is_some() {
                    "This torrent is already listed. You can remove the completed .torrent copy separately."
                } else {
                    "Adding this torrent requests removal of the completed download and its .torrent file."
                };
                ui.label(line(119., 22.), note);
                None
            } else {
                Some(line(92., source_h))
            }
        };
        if self.max_scroll > 0 {
            ui.button(
                rect(page_left, top - 37., 23., 24.),
                if self.scroll > 0 { "intake.up" } else { "" },
                "↑",
                false,
            );
            ui.button(
                rect(page_left + 25., top - 37., 23., 24.),
                if self.scroll < self.max_scroll {
                    "intake.down"
                } else {
                    ""
                },
                "↓",
                false,
            );
        }
        ui.p.frame(card, 8., pal.pane, pal.line);
        ui.viewport = card.inset(1.);
        let list_clip = ui.p.clip(ui.viewport);
        let mut row_y = card.y + padding as f32 - self.scroll as f32;
        for (i, g) in self.groups.iter().enumerate() {
            let height = group_height(g, c) as f32;
            let row = Rect::new(x + padding as f32, row_y, w - 2. * padding as f32, height);
            if row.y >= card.bottom() {
                break;
            }
            if row.bottom() > card.y {
                if c {
                    ui.package(row, g, i)
                } else {
                    ui.torrent(
                        row,
                        g,
                        i,
                        self.can_provider() && self.local,
                        self.managed.is_some(),
                        self.editors.source.text() == self.editors.reviewed,
                    )
                }
            }
            row_y += height;
        }
        if self.groups.is_empty() {
            let status = if matches!(self.pending, Some((SEND, _))) {
                "Waiting for JDownloader…"
            } else if self.pending.is_some() {
                "Reading…"
            } else if c && !self.notice.is_empty() {
                &self.notice
            } else if c {
                "Choose a .dlc, .ccf or .rsdf file."
            } else if !self.local && !self.can_provider() {
                "No torrent download route is available."
            } else {
                "Paste or choose torrents, then inspect the files."
            };
            let area = card.inset(12.);
            if c {
                let lines = crate::updates::wrap(ui.p, status, 12., area.w);
                let top = (area.cy() - lines.len() as f32 * 7.5).max(area.y);
                for (i, row) in lines.iter().enumerate() {
                    ui.label(Rect::new(area.x, top + i as f32 * 15., area.w, 15.), row);
                }
            } else {
                ui.label(area, status);
            }
        }
        ui.p.restore(list_clip);
        ui.viewport = bounds;
        if !c {
            let mut routed = self.groups.iter().filter(|g| g.provider).peekable();
            let cached = routed.peek().is_some() && routed.all(|g| g.cache == "Cached on TorBox");
            let warning = match (self.managed.is_some(), self.can_provider()) {
                (true, true) => {
                    "Server: other peers see the server's address. TorBox can fetch uncached files."
                }
                (false, true) if !cached => {
                    "This PC: other peers see this PC's address. TorBox: TorBox fetches uncached files, then sends them over HTTPS."
                }
                (false, true) => {
                    "This PC: other peers see this PC's address. TorBox: TorBox downloads it, then the files come over HTTPS."
                }
                (true, false) => {
                    "Other peers see the server's address. TorBox requires a usable torrent account."
                }
                (false, false) => {
                    "Other peers see this PC's address. TorBox requires a usable torrent account."
                }
            };
            ui.label(line(bottom + 12., hint_line), warning);
        }
        let folder = bottom + if c { 12. } else { 24. + hint_line };
        ui.label(
            line(folder, 16.),
            if self.managed.is_some() {
                "Destination folder on the server"
            } else if c {
                "Destination folder"
            } else {
                "Save to"
            },
        );
        let placeholder = if c && !self.default_folder.is_empty() {
            self.default_folder.as_str()
        } else if c {
            "Default download folder"
        } else {
            "Same folders as other downloads"
        };
        let locked = ui.locked;
        ui.locked &= !self.inspecting();
        ui.editors(
            &mut self.editors,
            source,
            rect(
                0.,
                folder + 20.,
                w - if self.managed.is_some() { 38. } else { 118. },
                30.,
            ),
            placeholder,
        );
        #[cfg(unix)]
        if source.is_some_and(|r| r.w > 0. && r.h > 0.) && !self.review_drawn {
            self.review_drawn = true;
            if let [group] = self.groups.as_slice()
                && self.editors.source.text() == group.input
            {
                crate::activation::review_smoke(&group.input);
            }
        }
        ui.locked = locked;
        if self.managed.is_none() {
            ui.button(
                rect(w - 110., folder + 24., 72., 26.),
                "intake.browse",
                "Browse…",
                false,
            );
        }
        ui.button(
            rect(w - 30., folder + 24., 30., 26.),
            if self.favorites.is_empty() {
                ""
            } else {
                "intake.favorite"
            },
            "★",
            false,
        );
        let invalid_destination = self.invalid_container_destination();
        if invalid_destination {
            ui.label(
                line(folder + 50., 12.),
                &format!(
                    "Enter a full destination path, e.g. {}.",
                    self.folder_style.example()
                ),
            );
        }
        if !c && let Some((description, msg)) = self.space_summary() {
            if compact {
                let left = if self.managed.is_some() { 195. } else { 60. };
                ui.label(rect(left, folder, w - left, 16.), &msg);
            } else {
                ui.label(line(folder + 62., 16.), &description);
                let chip = ui.p.measure(Face::Ui, 11., &msg) + 18.;
                ui.chip(rect(6., folder + 78., chip, 21.), &msg, false);
            }
        }
        let start = if c {
            folder + 62.
        } else if compact {
            folder + 55.
        } else {
            h - 122.
        };
        let reserved = if self.can_combine_packages.is_some() {
            184.
        } else {
            0.
        };
        let sw = (if c { 160_f32 } else { 180_f32 }).min(((w - 8. - reserved) / 2.).max(50.));
        ui.label(rect(0., start, sw, 16.), "Start");
        ui.label(rect(sw + 8., start, sw, 16.), "Queue");
        ui.select(
            rect(0., start + 20., sw, 30.),
            "intake.mode",
            MODES[self.mode].1,
        );
        ui.select(
            rect(sw + 8., start + 20., sw, 30.),
            if self.queues.len() > 1 {
                "intake.queue"
            } else {
                ""
            },
            &self.queues[self.queue].1,
        );
        if let Some(compatible) = self.can_combine_packages {
            let left = 2. * sw + 24.;
            let option = rect(left, start + 20., 162., 30.);
            let enabled = compatible && !self.grouping_locked;
            ui.check(
                option,
                if enabled { "intake.package" } else { "" },
                compatible && !self.separate_packages,
                false,
            );
            ui.p.text(
                Face::Ui,
                12.5,
                option.x + 21.,
                option.cy(),
                "Keep as one package",
                if enabled { pal.text } else { pal.faint },
                option.w - 21.,
            );
            if !compatible {
                ui.label(
                    rect(left, start, w - left, 16.),
                    "Archive passwords differ.",
                );
            }
        }
        let waiting = matches!(self.pending, Some((SEND, _)));
        if c {
            let top = start + 62.;
            if !compact {
                ui.p.frame(line(top, handoff_h), 8., pal.pane, pal.line);
                let hint = if self.managed.is_some() {
                    "JDownloader must be running on the selected server. Confirm the handoff there."
                } else {
                    "This is a separate choice. JDownloader has to be running on this computer, and it asks you to confirm there."
                };
                let available = w - 24.;
                let extended = format!("{hint} The links stay in");
                let (first, second) = if ui.p.measure(Face::Ui, 12., &extended) <= available {
                    (
                        extended.as_str(),
                        "JDownloader: they don't come back here. Closing only stops waiting.",
                    )
                } else {
                    (
                        hint,
                        "The links stay in JDownloader: they don't come back here. Closing only stops waiting.",
                    )
                };
                ui.label(rect(12., top + 12., available, hint_line), first);
                ui.label(
                    rect(12., top + 12. + hint_line, available, hint_line),
                    second,
                );
            }
            let controls = if compact {
                h - 86.
            } else {
                top + handoff_h - 38.
            };
            let send_w = 408.2_f32.min(w - 117.5);
            ui.button(
                rect(12., controls, send_w, 26.),
                if self.send { "intake.send" } else { "" },
                if compact || send_w < 400. {
                    "Open in JDownloader"
                } else {
                    "Open in JDownloader and wait for an answer there, for up to five minutes"
                },
                false,
            );
            ui.button(
                rect(20. + send_w, controls, 85.4, 26.),
                if waiting { "intake.stop" } else { "" },
                "Stop waiting",
                false,
            );
        }
        let foot = h - 56.;
        ui.p.rbox(rect(-18., foot, width - 2., 55.), 9., pal.bar);
        ui.p.fill(rect(-18., foot, width - 2., 10.), pal.bar);
        ui.p.fill(rect(-18., foot, width - 2., 1.), pal.line);
        let status = match self.pending {
            Some((ADD | PROVIDER | IMPORT, _)) => {
                "Adding… Closing won't undo an add. Check the download list before retrying."
            }
            Some((SEND, _)) => "Waiting for JDownloader…",
            Some((SPACE | SETTINGS_GET | SETTINGS_UPDATE, _)) => &self.notice,
            Some(_) => "Reading…",
            None => &self.notice,
        };
        let cancel_w = if waiting { 108. } else { 65. };
        let cancel = rect(w - cancel_w, foot + 13., cancel_w, 30.);
        let mut status_w = w - cancel_w - 14.;
        if !self.finished && (c || self.local || self.can_provider()) {
            let more = !self.reads.is_empty() || !self.writes.is_empty();
            let edited = !c && self.editors.source.text() != self.editors.reviewed;
            let (action, title) = if self.listed_source().is_some() {
                ("intake.cleanup", "Remove copy…".into())
            } else if edited {
                ("intake.read", "Inspect".into())
            } else if self.needs_provider_choice() {
                ("intake.provider", "Check TorBox".into())
            } else if more {
                ("intake.next", "Continue".into())
            } else if n > 0 && self.groups.iter().any(|g| g.provider_token.is_some()) {
                ("intake.add", "Review…".into())
            } else {
                (
                    if n > 0 && !self.expired() && !invalid_destination {
                        "intake.add"
                    } else {
                        ""
                    },
                    if c { "Add".into() } else { format!("Add {n}") },
                )
            };
            let add_w = (ui.p.measure(Face::Semibold, 12.5, &title) + 26.).max(50.);
            ui.button(
                rect(w - cancel_w - 8. - add_w, foot + 13., add_w, 30.),
                if self.pending.is_none_or(|(kind, _)| kind == SPACE) {
                    action
                } else {
                    ""
                },
                &title,
                true,
            );
            status_w -= add_w + 8.;
        }
        // Empty container previews already show the status in the list.
        if !c || !self.groups.is_empty() {
            if c {
                for (i, row) in crate::updates::wrap(ui.p, status, 12., status_w)
                    .iter()
                    .take(3)
                    .enumerate()
                {
                    ui.label(rect(0., foot + 5. + i as f32 * 15., status_w, 15.), row);
                }
            } else {
                ui.label(rect(0., foot + 8., status_w, 40.), status);
            }
        }
        if crate::feedback::keyboard() {
            ui.p.rbox(
                cancel.inset(-4.),
                10.,
                if dark { DARK.accent } else { pal.accent },
            );
            ui.p.rbox(cancel.inset(-2.), 8., pal.bar);
        }
        ui.button(
            cancel,
            "intake.cancel",
            if self.finished {
                "Close"
            } else if waiting {
                "Stop and close"
            } else {
                "Cancel"
            },
            false,
        );
        ui.p.restore(clip);
        if !ui.locked || self.inspecting() {
            if self.editors.focus_source {
                crate::menu_bar::draw_textarea_menu(&mut self.editors.source, ui.p, &pal, bounds)
            } else {
                self.editors.input.draw_menu(ui.p, &pal, bounds)
            }
        }
    }
    pub fn timer<M: 'static>(&mut self, cx: &mut Cx<'_, M>, name: &str) {
        if !self.visible
            || (self.busy() && !self.inspecting())
            || self.review.is_some()
            || self.cleanup_sent
        {
            return;
        }
        let e = &mut self.editors;
        if e.focus_source {
            e.source.on_timer(cx, e.area, name);
        } else {
            e.dest.on_timer(cx, &mut e.input, e.bounds, name);
        }
    }
    pub fn event<M: 'static>(&mut self, cx: &mut Cx<'_, M>, event: &Event) -> bool {
        if !self.visible {
            return false;
        }
        let busy = (self.busy() && !self.inspecting())
            || self.review.is_some()
            || self.cleanup_sent
            || (self.container && self.finished);
        let e = &mut self.editors;
        if !busy {
            cx.set_ime_focus(e.caret);
            let tab = matches!(event,Event::Key(k) if k.name==Some(KeyName::Tab) && !k.mods.ctrl && !k.mods.alt);
            if tab
                && !self.container
                && self.source_job.is_none()
                && !e.source.menu_open()
                && !e.input.menu_open()
            {
                cx.cancel_ime_composition();
                e.source.cancel();
                e.source.set_preedit(None);
                e.input.cancel();
                e.dest.field_mut().set_preedit(None);
                e.focus_source = !e.focus_source;
                cx.request_redraw_all();
                return true;
            }
            for source in [e.focus_source, !e.focus_source] {
                if source && !self.container && self.source_job.is_none() {
                    let result = e.source.on_event(cx, e.area, e.focus_source, event);
                    if result == Outcome::Focus {
                        e.focus_source = true
                    }
                    if result == Outcome::Edited {
                        self.supersede_read();
                        cx.request_redraw_all();
                        return true;
                    }
                    if result.taken() {
                        cx.request_redraw_all();
                        return true;
                    }
                } else if !source {
                    let result =
                        e.input
                            .framed_event(cx, &mut e.dest, e.bounds, !e.focus_source, event);
                    if result == FieldOutcome::Focus {
                        e.focus_source = false
                    }
                    if result == FieldOutcome::Edited {
                        self.destination_changed();
                        cx.request_redraw_all();
                        return true;
                    }
                    if result.taken() {
                        cx.request_redraw_all();
                        return true;
                    }
                }
            }
        }
        if let Event::Wheel { dy, .. } = event
            && *dy != 0.
        {
            let amount = if self.review.is_some() {
                1
            } else {
                dy.abs().round().max(31.) as usize
            };
            self.scroll = if *dy < 0. {
                self.scroll.saturating_add(amount).min(self.max_scroll)
            } else {
                self.scroll.saturating_sub(amount)
            };
            cx.request_redraw_all();
            return true;
        }
        false
    }
}
