//! Compact Smart Add first step for single links, matching usability-preview.html.
//! Preserves all existing guardrails (managed disclosure, auth, duplicates, review,
//! no fake cache, and no extra probing) and expands all controls under More options.
use super::*;

pub(super) const COMPACT_HEIGHT: f32 = 488.;

pub(super) fn folder_key(folder: &str) -> String {
    if folder.as_bytes().get(1) == Some(&b':') || folder.starts_with("\\\\") {
        folder
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_lowercase()
    } else {
        folder.to_owned()
    }
}
const CLOUD: &str = "M4 13a3 3 0 0 1 0-6a4 4 0 0 1 8 0a3 3 0 0 1 0 6z";

#[derive(Debug, PartialEq, Eq)]
pub(super) struct RouteOption {
    pub(super) title: String,
    pub(super) hint: String,
    pub(super) pressed: bool,
    pub(super) enabled: bool,
    pub(super) cached: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) struct SingleRoutes {
    pub(super) local: RouteOption,
    pub(super) cloud: RouteOption,
    pub(super) note: String,
}

fn draw_route_card(
    ui: &mut Form<'_, '_>,
    r: Rect,
    icon: &str,
    option: &RouteOption,
    action: &str,
    dark: bool,
) {
    let pal = ui.pal;
    let good = if dark { [118, 213, 172] } else { [19, 116, 81] };
    let enabled = option.enabled && !ui.busy && !action.is_empty();
    let fill = if option.cached || option.pressed || enabled {
        pal.pane
    } else {
        pal.field
    };
    let border = if option.pressed {
        pal.accent
    } else if option.cached {
        good
    } else {
        pal.line
    };
    ui.p.frame(r, 7., fill, border);
    if option.cached {
        ui.p.rbox_a(r.inset(1.), 6., good, if dark { 0.09 } else { 0.08 });
    } else if option.pressed {
        ui.p.rbox_a(r.inset(1.), 6., pal.accent, if dark { 0.11 } else { 0.07 });
    }
    let icon_color = if option.cached {
        good
    } else if option.pressed {
        pal.accent
    } else if enabled {
        pal.text
    } else {
        pal.muted
    };
    let title_color = if option.cached {
        good
    } else if option.pressed || enabled {
        pal.text
    } else {
        pal.muted
    };
    let hint_color = if option.cached { good } else { pal.muted };
    ui.p.icon(icon, 16., r.x + 19., r.cy(), icon_color);
    let check_space = if option.pressed { 28. } else { 10. };
    let text_w = (r.w - 36. - check_space).max(0.);
    let title_y = r.y + (r.h * 0.33).max(11.);
    let hint_y = r.y + (r.h * 0.70).min(r.h - 9.);
    ui.p.text(
        Face::Semibold,
        13.,
        r.x + 36.,
        title_y,
        &option.title,
        title_color,
        text_w,
    );
    ui.p.text(
        if option.cached {
            Face::Semibold
        } else {
            Face::Ui
        },
        11.5,
        r.x + 36.,
        hint_y,
        &option.hint,
        hint_color,
        text_w,
    );
    if option.pressed {
        ui.p.icon(glyph::CHECK, 14., r.right() - 16., r.cy(), pal.accent);
    }
    if enabled {
        ui.register(r, action);
    }
}

fn draw_more_toggle(ui: &mut Form<'_, '_>, r: Rect, expanded: bool) {
    let text = if expanded {
        "Fewer options"
    } else {
        "More options"
    };
    let glyph = if expanded { glyph::UP } else { glyph::DOWN };
    let color = if ui.busy { ui.pal.muted } else { ui.pal.accent };
    ui.p.frame(r, 5., ui.pal.pane, ui.pal.line);
    ui.p.text(
        Face::Semibold,
        12.,
        r.x + 10.,
        r.cy(),
        text,
        color,
        (r.w - 28.).max(0.),
    );
    ui.p.icon(glyph, 12., r.right() - 13., r.cy(), color);
    ui.register(r, "add.advanced");
}

impl Add {
    pub(super) fn single_expanded(&self) -> bool {
        self.advanced || (self.control.is_none() && self.focus != 0)
    }

    pub(super) fn can_single_route(&self) -> bool {
        self.rows.len() == 1 && self.rows[0].selected && !self.refused && self.can_route(0)
    }

    pub(super) fn set_single_route(&mut self, remote: bool) {
        if !self.can_single_route() {
            return;
        }
        if self.rows[0].via.remote() != remote {
            self.invalidate();
        }
        let row = &mut self.rows[0];
        row.via = match (row.ordinary_link, remote) {
            (true, false) => Route::Direct,
            (true, true) => Route::TorBoxWeb,
            (false, false) => Route::LocalMagnet,
            (false, true) => Route::Torrent,
        };
        row.provider_chosen = row.via == Route::Torrent;
        // Re-clicking the selected cloud card is not a request to spend
        // uncached quota. The explicit Routing menu can lift the restriction.
        if !remote {
            row.only_if_cached = false;
        }
        row.label = format!("Link 1 · {}", row.via.name());
        self.notice.clear();
        self.control = Some(
            if remote {
                "add.routeTorbox"
            } else {
                "add.routeLocal"
            }
            .into(),
        );
    }

    pub(super) fn single_display_name(&self, row: &Row) -> String {
        if row.ordinary_link || row.via.direct() {
            if let Some(name) = self.choices.metadata_name.as_deref()
                && row.via.direct()
            {
                return name.to_owned();
            }
            if let Ok((host, file)) = address(&row.url) {
                return if file.is_empty() {
                    if inputs::no_path(&row.url) {
                        format!("{host} · No file path")
                    } else {
                        host.to_owned()
                    }
                } else {
                    file.replace("%20", " ")
                };
            }
        }
        if matches!(row.via, Route::Torrent | Route::LocalMagnet)
            || row.route().is_some_and(|(k, _)| k == "Magnet")
        {
            let base = row
                .url
                .split_once('?')
                .and_then(|(_, args)| args.split('&').find_map(|kv| kv.strip_prefix("dn=")))
                .filter(|s| !s.is_empty())
                .unwrap_or("Magnet");
            return base.replace('+', " ").replace("%20", " ");
        }
        row.label.clone()
    }

    pub(super) fn single_routes(&self) -> SingleRoutes {
        let local_title = self.target_name().to_owned();
        let cloud_title = self
            .rows
            .first()
            .and_then(|r| r.torrent_badge.as_ref())
            .map_or("TorBox", |b| b.provider.as_str())
            .to_owned();
        let switchable = self.can_single_route();
        let Some(row) = self.rows.first() else {
            return SingleRoutes {
                local: RouteOption {
                    title: local_title,
                    hint: if self.managed.is_some() {
                        "Direct on server"
                    } else {
                        "Direct from source"
                    }
                    .into(),
                    pressed: false,
                    enabled: false,
                    cached: false,
                },
                cloud: RouteOption {
                    title: cloud_title,
                    hint: if self.managed.is_some() {
                        "Direct on server"
                    } else if self.provider_configured {
                        "Paste a link to check"
                    } else {
                        "Not configured"
                    }
                    .into(),
                    pressed: false,
                    enabled: false,
                    cached: false,
                },
                note: "Enter a direct link, paste a list or expand a range such as [01-24].".into(),
            };
        };

        if self.auth {
            return SingleRoutes {
                local: RouteOption {
                    title: local_title,
                    hint: "Direct from source".into(),
                    pressed: row.selected,
                    enabled: false,
                    cached: false,
                },
                cloud: RouteOption {
                    title: cloud_title,
                    hint: "Site login · direct only".into(),
                    pressed: false,
                    enabled: false,
                    cached: false,
                },
                note: "HTTP Basic login uses This PC only.".into(),
            };
        }

        if let Some(name) = self.managed.as_deref() {
            if row.via.remote() {
                let hint = match row.via {
                    Route::Hoster if row.excluded && !row.selected => {
                        "Unavailable or limit reached"
                    }
                    Route::Hoster => "Hoster link",
                    Route::Folder(..) => "Provider folder",
                    _ => "Via provider",
                };
                return SingleRoutes {
                    local: RouteOption {
                        title: local_title,
                        hint: "Provider only".into(),
                        pressed: false,
                        enabled: false,
                        cached: false,
                    },
                    cloud: RouteOption {
                        title: cloud_title,
                        hint: hint.into(),
                        pressed: row.selected,
                        enabled: false,
                        cached: false,
                    },
                    note: format!("Check, Start or Queue sends full URLs and queries to {name}."),
                };
            }
            if row.problem.is_some() {
                return SingleRoutes {
                    local: RouteOption {
                        title: local_title,
                        hint: if row.route().is_some() {
                            "Use action below"
                        } else {
                            "Unsupported link"
                        }
                        .into(),
                        pressed: false,
                        enabled: false,
                        cached: false,
                    },
                    cloud: RouteOption {
                        title: cloud_title,
                        hint: "Unavailable on server".into(),
                        pressed: false,
                        enabled: false,
                        cached: false,
                    },
                    note: row.route().map_or_else(
                        || row.label.clone(),
                        |_| format!("Use the action below to continue on {name}."),
                    ),
                };
            }
            let unchecked = self.provider_configured && row.via == Route::Plain;
            return SingleRoutes {
                local: RouteOption {
                    title: local_title,
                    hint: if unchecked {
                        "Direct after check"
                    } else {
                        "Direct on server"
                    }
                    .into(),
                    pressed: row.selected && !unchecked,
                    enabled: false,
                    cached: false,
                },
                cloud: RouteOption {
                    title: cloud_title,
                    hint: if unchecked {
                        "Not checked yet"
                    } else {
                        "Unavailable on server"
                    }
                    .into(),
                    pressed: false,
                    enabled: false,
                    cached: false,
                },
                note: format!(
                    "Check, Start and Queue send the full URL, including its query, to {name}."
                ),
            };
        }

        match &row.via {
            Route::Torrent | Route::LocalMagnet => {
                let is_magnet = row.input_route().is_some_and(|(k, _)| k == "Magnet");
                let local_hint = if !is_magnet {
                    "Provider only"
                } else if !self.local_torrents || self.torrents_disabled {
                    "Local torrents off"
                } else {
                    "Local torrent engine"
                };
                let (cloud_hint, is_cached) = match row.cached {
                    Some(true) if !row.accepted => ("Cached · ready now", true),
                    Some(false) => ("Not cached", false),
                    _ => ("Cache unknown", false),
                };
                let note = if !row.selected {
                    "Select this link to choose a route.".into()
                } else if row.only_if_cached {
                    "Cached only. TorBox will refuse an uncached fetch.".into()
                } else if is_cached {
                    if row.via == Route::Torrent {
                        format!("Ready to download from {cloud_title}.")
                    } else {
                        format!("Choose {cloud_title} to use the cached copy.")
                    }
                } else if row.cached == Some(false) {
                    format!("{cloud_title} must fetch this file first.")
                } else {
                    format!("Cache status unknown. {cloud_title} may need to fetch this file.")
                };
                SingleRoutes {
                    local: RouteOption {
                        title: local_title,
                        hint: local_hint.into(),
                        pressed: row.via == Route::LocalMagnet && row.selected,
                        enabled: switchable,
                        cached: false,
                    },
                    cloud: RouteOption {
                        title: cloud_title,
                        hint: cloud_hint.into(),
                        pressed: row.via == Route::Torrent && row.selected,
                        enabled: switchable,
                        cached: is_cached,
                    },
                    note,
                }
            }
            Route::Direct | Route::TorBoxWeb => {
                let cloud_available = switchable || row.via == Route::TorBoxWeb;
                let cloud_hint = if cloud_available {
                    "Cache unknown"
                } else if !self.provider_configured {
                    "Not configured"
                } else {
                    "Unavailable"
                };
                let note = if row.duplicate && !row.selected {
                    "Already in the list. Select the link to download again.".into()
                } else if !row.selected {
                    "Select this link to download.".into()
                } else if cloud_available {
                    format!("Cache status unknown. {cloud_title} may need to fetch this file.")
                } else if self.provider_configured {
                    "Direct download only for this link.".into()
                } else {
                    String::new()
                };
                SingleRoutes {
                    local: RouteOption {
                        title: local_title,
                        hint: "Direct from source".into(),
                        pressed: row.via == Route::Direct && row.selected,
                        enabled: switchable,
                        cached: false,
                    },
                    cloud: RouteOption {
                        title: cloud_title,
                        hint: cloud_hint.into(),
                        pressed: row.via == Route::TorBoxWeb && row.selected,
                        enabled: switchable,
                        cached: false,
                    },
                    note,
                }
            }
            Route::Hoster | Route::Folder(..) => {
                let hint = match row.via {
                    Route::Hoster if row.excluded && !row.selected => {
                        "Unavailable or limit reached"
                    }
                    Route::Hoster => "Hoster link",
                    Route::Folder(..) => "Provider folder",
                    _ => "Via provider",
                };
                let note = match row.via {
                    Route::Hoster => "Open Provider options for site or archive passwords.",
                    Route::Folder(..) => "Folder links ask which files to download.",
                    _ => "",
                };
                SingleRoutes {
                    local: RouteOption {
                        title: local_title,
                        hint: "Provider only".into(),
                        pressed: false,
                        enabled: false,
                        cached: false,
                    },
                    cloud: RouteOption {
                        title: cloud_title,
                        hint: hint.into(),
                        pressed: row.selected,
                        enabled: false,
                        cached: false,
                    },
                    note: note.into(),
                }
            }
            Route::Unknown | Route::Recheck | Route::Unsupported | Route::Unconfirmed => {
                let note = match row.via {
                    Route::Unknown => {
                        "Could not confirm the route. Open Provider options to retry or download directly."
                    }
                    Route::Unconfirmed => "Check downloads before adding this link again.",
                    _ => "Open Provider options to review this link.",
                };
                SingleRoutes {
                    local: RouteOption {
                        title: local_title,
                        hint: "Review route".into(),
                        pressed: false,
                        enabled: false,
                        cached: false,
                    },
                    cloud: RouteOption {
                        title: cloud_title,
                        hint: row.via.name().into(),
                        pressed: false,
                        enabled: false,
                        cached: false,
                    },
                    note: note.into(),
                }
            }
            Route::Plain => {
                if let Some((kind, _)) = row.route() {
                    let can_check_provider = self.provider_configured && kind != "Container";
                    let compact =
                        !self.single_expanded() && !self.refused && self.uncertain.is_none();
                    SingleRoutes {
                        local: RouteOption {
                            title: local_title,
                            hint: if kind == "Container" {
                                "Import link container"
                            } else {
                                "Open torrent sheet"
                            }
                            .into(),
                            pressed: false,
                            enabled: compact,
                            cached: false,
                        },
                        cloud: RouteOption {
                            title: cloud_title,
                            hint: if can_check_provider {
                                "Open Provider options"
                            } else {
                                "Not applicable"
                            }
                            .into(),
                            pressed: false,
                            enabled: compact && can_check_provider,
                            cached: false,
                        },
                        note: if can_check_provider {
                            "Open the torrent sheet or check cache in Provider options."
                        } else if compact {
                            "Choose This PC to continue."
                        } else {
                            "Use the action below to continue."
                        }
                        .into(),
                    }
                } else if row.problem.is_some() {
                    SingleRoutes {
                        local: RouteOption {
                            title: local_title,
                            hint: "Unsupported link".into(),
                            pressed: false,
                            enabled: false,
                            cached: false,
                        },
                        cloud: RouteOption {
                            title: cloud_title,
                            hint: "Unavailable".into(),
                            pressed: false,
                            enabled: false,
                            cached: false,
                        },
                        note: row.label.clone(),
                    }
                } else if self.provider_configured {
                    SingleRoutes {
                        local: RouteOption {
                            title: local_title,
                            hint: "Direct after check".into(),
                            pressed: false,
                            enabled: false,
                            cached: false,
                        },
                        cloud: RouteOption {
                            title: cloud_title,
                            hint: "Not checked yet".into(),
                            pressed: false,
                            enabled: false,
                            cached: false,
                        },
                        note: if row.duplicate && !row.selected {
                            "Already in the list. Select the link to download again."
                        } else {
                            "Check the provider route before adding."
                        }
                        .into(),
                    }
                } else {
                    SingleRoutes {
                        local: RouteOption {
                            title: local_title,
                            hint: "Direct from source".into(),
                            pressed: row.selected,
                            enabled: false,
                            cached: false,
                        },
                        cloud: RouteOption {
                            title: cloud_title,
                            hint: "Not configured".into(),
                            pressed: false,
                            enabled: false,
                            cached: false,
                        },
                        note: if row.duplicate && !row.selected {
                            "Already in the list. Select the link to download again."
                        } else {
                            ""
                        }
                        .into(),
                    }
                }
            }
        }
    }

    pub(super) fn single_needed(&self) -> Option<u64> {
        let r = self.rows.first().filter(|r| r.selected && !r.accepted)?;
        if r.via.direct() {
            self.choices.needed
        } else {
            r.torrent_badge.as_ref()?.size
        }
    }

    pub(super) fn destination_summary(&self) -> (String, bool) {
        let queue = self
            .queues
            .get(self.queue)
            .map_or("Default queue", |q| q.name.as_str());
        let folder = if let Some(dest) = self.value(DEST) {
            dest.to_owned()
        } else if !self.single_folder
            && let Some(cat) = self.choices.category_folder.as_deref()
        {
            format!("{cat} · by category")
        } else if let Some(dest) = self.destination() {
            dest.to_owned()
        } else {
            "Host download folder".into()
        };
        let mut parts = vec![queue.to_owned(), folder];
        let mut warn = false;
        if self.choices.pending.is_some() {
            parts.push("Checking free space…".into());
        } else if let Some(path) = self.space_path()
            && let Some((measured, row)) = &self.choices.measured
            && measured == path
        {
            let (text, problem) = choices::space_text(row, self.single_needed());
            warn = problem;
            parts.push(text);
        }
        if self.later {
            parts.push("Download later".into());
        }
        match self.policy {
            1 => parts.push("Overwrite".into()),
            2 => parts.push("Fail if exists".into()),
            _ => {}
        }
        if self.category != 0 {
            parts.push(self.categories[self.category].1.clone());
        }
        (parts.join(" · "), warn)
    }

    fn forecast(&self, ui: &mut Form<'_, '_>, x: f32, y: f32, w: f32, s: f32) {
        let item = self.rows.first().filter(|r| r.selected && !r.accepted);
        let needed = self.single_needed();
        let folder = self.space_path().unwrap_or_default();
        let (pending, unknown) = self
            .unfinished
            .get(&folder_key(folder))
            .copied()
            .unwrap_or_default();
        let free = self
            .choices
            .measured
            .as_ref()
            .filter(|(path, row)| {
                !folder.is_empty()
                    && path == folder
                    && row["insideContainer"] != true
                    && self.choices.pending.is_none()
            })
            .and_then(|(_, row)| row["freeBytes"].as_u64());
        let budget = pending.saturating_add(needed.unwrap_or_default());
        let mut title = if item.is_some() {
            "1 selected".to_owned()
        } else {
            "None selected".to_owned()
        };
        if let Some(n) = needed {
            title.push_str(&format!(" · {}", choices::size(n)));
        }
        let mut note = format!(
            "Unfinished downloads in this folder: {}",
            choices::size(pending)
        );
        if unknown > 0 || item.is_some() && needed.is_none() {
            note.push_str(" · unknown sizes excluded");
        }
        let warn = free.is_some_and(|n| budget > n);
        let right = match free {
            Some(n) if warn => format!("{} short", choices::size(budget - n)),
            Some(n) => format!("Est. {} left", choices::size(n - budget)),
            None => "Space unknown".into(),
        };
        let ink = if warn { ui.pal.warn } else { ui.pal.accent };
        let label_w = ui.p.measure(Face::Semibold, 12., &right);
        ui.p.text(
            Face::Semibold,
            12.,
            x,
            y + 10. * s,
            &title,
            ui.pal.text,
            w - label_w - 8.,
        );
        ui.p.text(
            Face::Semibold,
            12.,
            x + w - label_w,
            y + 10. * s,
            &right,
            ink,
            label_w + 1.,
        );
        ui.p.fill(Rect::new(x, y + 24. * s, w, 3. * s), ui.pal.line);
        if let Some(n) = free
            && budget > 0
        {
            let frac = (budget as f32 / n.max(1) as f32).min(1.);
            ui.p.fill(Rect::new(x, y + 24. * s, w * frac, 3. * s), ink);
        }
        ui.label(
            Rect::new(x, y + 30. * s, w, 20. * s),
            if folder.is_empty() {
                "Choose a destination for a space estimate."
            } else {
                &note
            },
        );
    }

    fn draw_compact_summary(&self, ui: &mut Form<'_, '_>, card: Rect, item: &Row, label: &str) {
        let direct = item.via.direct();
        let bytes = if direct {
            self.choices.needed
        } else {
            item.torrent_badge.as_ref().and_then(|b| b.size)
        };
        // Reserve the trailing columns independently of the filename, even when deselected.
        let mut right = card.right() - 10.;
        if let Some(n) = bytes {
            let size = choices::size(n);
            let w = ui.p.measure(Face::Ui, 12., &size);
            right -= w;
            ui.p.text(Face::Ui, 12., right, card.cy(), &size, ui.pal.muted, w + 1.);
            right -= 10.;
        }

        let files = item.files.as_ref().filter(|_| item.via == Route::Torrent);
        let summary = files.map(|f| f.summary());
        let (action, caption) = if !direct {
            (
                "add.review.open",
                summary.as_deref().unwrap_or("Provider options…"),
            )
        } else if self.probe.is_some() {
            ("add.cancelCheck", "Cancel check")
        } else if self.managed.is_some() {
            ("add.check", "Check on server")
        } else if self.provider_configured && item.via == Route::Plain {
            ("add.check", "Check route")
        } else {
            ("add.check", "Check again")
        };
        let h = (card.h - 4.).min(26.);
        let y = card.cy() - h / 2.;
        let w = (ui.p.measure(Face::Ui, 12., caption).ceil() + 10.).min(card.w * 0.44);
        let secondary = Rect::new(right - w, y, w, h);
        right = secondary.x - 6.;
        let existing = self.existing_id().is_some().then(|| {
            let r = Rect::new(right - 104., y, 104., h);
            right = r.x - 6.;
            r
        });
        let x = card.x + 34.;
        let selectable = direct || (item.eligible() && !item.accepted);
        if selectable {
            ui.check(Rect::new(right - 22., y, 30., h), "", "", item.selected);
            ui.register(
                Rect::new(card.x + 3., y, (right - card.x - 3.).max(0.), h),
                "add.row.0",
            );
            right -= 26.;
        }
        let status = (direct
            && !self.preview.is_empty()
            && bytes.is_none()
            && self.choices.metadata_name.is_none())
        .then(|| format!("{} · {label}", self.preview));
        ui.p.text(
            Face::Semibold,
            12.,
            x,
            card.cy(),
            status.as_deref().unwrap_or(label),
            if self.refused {
                ui.pal.warn
            } else {
                ui.pal.text
            },
            (right - x).max(0.),
        );
        if let Some(r) = existing {
            ui.button(r, "add.selectExisting", "Select existing", false);
        }
        ui.p.text(
            Face::Ui,
            12.,
            secondary.x + 5.,
            card.cy(),
            caption,
            if ui.busy { ui.pal.muted } else { ui.pal.accent },
            w - 9.,
        );
        ui.register(secondary, action);
    }

    fn draw_single_card(&self, ui: &mut Form<'_, '_>, card: Rect, s: f32) {
        let compact = !self.single_expanded();
        let fill = if compact { ui.pal.field } else { ui.pal.pane };
        ui.p.frame(card, if compact { 6. } else { 7. }, fill, ui.pal.line);
        let pad = if compact { 10. } else { 12. };
        let mut inner_x = card.x + pad;
        let mut inner_w = (card.w - pad * 2.).max(0.);
        let Some(item) = self.rows.first() else {
            ui.label(
                Rect::new(inner_x, card.y + 8. * s, inner_w, card.h - 16. * s),
                "Paste an HTTP/HTTPS link, magnet, .torrent path, or link container.",
            );
            return;
        };
        let mut display_name = self.single_display_name(item);
        if compact {
            if !crate::file_icons::draw(ui.p, &display_name, false, inner_x + 8., card.cy()) {
                ui.p.text(Face::Ui, 14., inner_x, card.cy(), "📄", ui.pal.muted, 20.);
            }
            inner_x += 24.;
            inner_w -= 24.;
        } else if let Some(n) = item.torrent_badge.as_ref().and_then(|b| b.size) {
            display_name.push_str(&format!(" ({})", display_size(n)));
        }
        let top_row = Rect::new(inner_x, card.y + 5. * s, inner_w, 22. * s);
        let bot_row = Rect::new(inner_x, card.y + 29. * s, inner_w, 23. * s);
        let label = if item.duplicate {
            format!("Already in list · {display_name}")
        } else {
            display_name
        };

        if compact && (!item.via.direct() || item.problem.is_none()) {
            self.draw_compact_summary(ui, card, item, &label);
        } else if !item.via.direct() {
            let btn_w = 136.;
            ui.check(
                Rect::new(
                    top_row.x,
                    top_row.y,
                    (inner_w - btn_w - 8.).max(0.),
                    top_row.h,
                ),
                if item.eligible() && !item.accepted {
                    "add.row.0"
                } else {
                    ""
                },
                &label,
                item.selected,
            );
            let sub = if let Some(files) = &item.files
                && item.via == Route::Torrent
            {
                files.summary()
            } else if item.via == Route::LocalMagnet {
                "Local torrent · chooses files when ready".into()
            } else if item.via == Route::Torrent {
                "Torrent via TorBox".into()
            } else if item.via == Route::TorBoxWeb {
                "Download via TorBox web".into()
            } else {
                item.label.clone()
            };
            ui.label(
                Rect::new(
                    bot_row.x + 27.,
                    bot_row.y,
                    (inner_w - btn_w - 35.).max(0.),
                    bot_row.h,
                ),
                &sub,
            );
            ui.button(
                Rect::new(
                    card.right() - pad - btn_w,
                    (card.cy() - 13. * s).round(),
                    btn_w,
                    26. * s,
                ),
                "add.review.open",
                "Provider options…",
                false,
            );
        } else if let Some((kind, action)) = item.route() {
            if self.single_routes().local.enabled {
                ui.p.text(
                    Face::Semibold,
                    13.,
                    inner_x,
                    card.cy(),
                    &label,
                    ui.pal.text,
                    (inner_w - 74.).max(0.),
                );
                ui.chip(
                    Rect::new(inner_x + inner_w - 66., card.cy() - 10., 66., 20.),
                    kind,
                    "",
                );
                return;
            }
            let show_provider =
                self.provider_configured && self.managed.is_none() && kind != "Container";
            let handoff_w = if kind == "Container" { 166. } else { 174. };
            let prov_w = if show_provider { 134. } else { 0. };
            let right_w = handoff_w + if show_provider { prov_w + 8. } else { 0. };
            let chip_w = 66.;
            let name_w = (inner_w - right_w - chip_w - 16.).max(0.);
            ui.p.text(
                Face::Semibold,
                13.,
                inner_x,
                card.cy(),
                &label,
                ui.pal.text,
                name_w,
            );
            ui.chip(
                Rect::new(
                    inner_x + name_w + 6.,
                    (card.cy() - 10. * s).round(),
                    chip_w,
                    (20. * s).clamp(16., 20.),
                ),
                kind,
                "",
            );
            let btn_h = 26. * s;
            let btn_y = (card.cy() - btn_h / 2.).round();
            if show_provider {
                ui.button(
                    Rect::new(card.right() - pad - prov_w, btn_y, prov_w, btn_h),
                    "add.review.open",
                    "Provider options…",
                    false,
                );
            }
            let handoff_x = card.right() - pad - right_w;
            ui.button(
                Rect::new(handoff_x, btn_y, handoff_w, btn_h),
                &format!("{action}.0"),
                if kind == "Container" {
                    "Import link container…"
                } else {
                    "Add torrent or magnet…"
                },
                false,
            );
        } else if item.problem.is_some() {
            ui.label(
                Rect::new(inner_x, card.y + 8. * s, inner_w, card.h - 16. * s),
                &label,
            );
        } else {
            let existing = self.existing_id().is_some();
            let existing_w = if existing { 114. } else { 0. };
            ui.check(
                Rect::new(
                    top_row.x,
                    top_row.y,
                    (inner_w - existing_w - if existing { 8. } else { 0. }).max(0.),
                    top_row.h,
                ),
                "add.row.0",
                &label,
                item.selected,
            );
            if existing {
                ui.button(
                    Rect::new(
                        card.right() - pad - existing_w,
                        top_row.y,
                        existing_w,
                        top_row.h,
                    ),
                    "add.selectExisting",
                    "Select existing",
                    false,
                );
            }
            let checking = self.probe == Some(self.revision);
            let check_text = if self.probe.is_some() {
                "Cancel check"
            } else if self.managed.is_some() {
                "Check on server"
            } else if self.provider_configured && item.via == Route::Plain {
                "Check route"
            } else {
                "Check again"
            };
            let check_w = if self.managed.is_some() { 118. } else { 104. };
            ui.label(
                Rect::new(
                    bot_row.x + 27.,
                    bot_row.y,
                    (inner_w - check_w - 35.).max(0.),
                    bot_row.h,
                ),
                if checking {
                    "Checking file information…"
                } else if self.provider_configured && item.via == Route::Plain {
                    "Check the provider route before adding."
                } else if self.preview.is_empty() && self.managed.is_some() {
                    "Optional: check the file name and size before adding."
                } else if self.preview.is_empty() {
                    "Check the file name and size before adding."
                } else {
                    &self.preview
                },
            );
            ui.button(
                Rect::new(card.right() - pad - check_w, bot_row.y, check_w, bot_row.h),
                if self.probe.is_some() {
                    "add.cancelCheck"
                } else {
                    "add.check"
                },
                check_text,
                false,
            );
        }
    }

    pub(super) fn draw_single(
        &mut self,
        ui: &mut Form<'_, '_>,
        x: f32,
        top: f32,
        w: f32,
        s: f32,
        dark: bool,
    ) {
        let expanded = self.single_expanded();
        let routes = self.single_routes();
        let handoff = self.rows.first().and_then(Row::route);
        let gap = 8.;
        let col_w = ((w - gap) / 2.).max(0.);
        let route_h = if expanded { 50. * s } else { 54. * s };
        draw_route_card(
            ui,
            Rect::new(x, top, col_w, route_h),
            glyph::SYSTEM,
            &routes.local,
            match handoff {
                Some(("Container", _)) => "add.container.0",
                Some(_) => "add.torrent.0",
                None => "add.routeLocal",
            },
            dark,
        );
        draw_route_card(
            ui,
            Rect::new(x + col_w + gap, top, col_w, route_h),
            CLOUD,
            &routes.cloud,
            if handoff.is_some() {
                "add.review.open"
            } else {
                "add.routeTorbox"
            },
            dark,
        );

        let card_top = if expanded {
            top + route_h + 6. * s
        } else {
            if !routes.note.is_empty() {
                ui.label(
                    Rect::new(x + 2., top + route_h + 4. * s, w - 4., 18. * s),
                    &routes.note,
                );
            }
            top + route_h + 26. * s
        };
        let card_h = if expanded { 54. * s } else { 34. * s };
        self.draw_single_card(ui, Rect::new(x, card_top, w, card_h), s);

        let summary_y = card_top + card_h + if expanded { 6. * s } else { 10. * s };
        let summary_h = if expanded { 24. * s } else { 28. * s };
        let more_w = 118.;
        let (summary, warn) = self.destination_summary();
        ui.p.text(
            Face::Ui,
            12.,
            x + 2.,
            summary_y + summary_h / 2.,
            &summary,
            if warn { ui.pal.warn } else { ui.pal.muted },
            (w - more_w - 12.).max(0.),
        );
        draw_more_toggle(
            ui,
            Rect::new(x + w - more_w, summary_y, more_w, summary_h),
            expanded,
        );

        if !expanded {
            self.forecast(ui, x, summary_y + summary_h + 9. * s, w, s);
            return;
        }

        let div_y = summary_y + summary_h + 4. * s;
        ui.p.fill(Rect::new(x, div_y, w, 1.), ui.pal.line);
        let my = div_y + 6. * s;

        ui.label(Rect::new(x, my, w, 18. * s), "Destination folder");
        self.draw_space(ui, Rect::new(x, my, w, 18. * s));
        let folder = self
            .destination()
            .unwrap_or("Host download folder")
            .to_owned();
        ui.editor(
            self,
            DEST,
            Rect::new(x, my + 20. * s, w - 118., 30. * s),
            &folder,
        );
        ui.button(
            Rect::new(x + w - 110., my + 22. * s, 72., 26. * s),
            "add.browse",
            "Browse…",
            false,
        );
        let remember = Rect::new(x + w - 30., my + 22. * s, 30., 26. * s);
        ui.p.frame(remember, 6., ui.pal.pane, ui.pal.line);
        if self.choices.is_favorite(self.destination()) {
            ui.p.text_center(Face::Ui, 12., remember, "★", ui.pal.text);
        } else {
            ui.p.icon(glyph::STAR, 14., remember.cx(), remember.cy(), ui.pal.text);
        }
        ui.register(remember, "add.favorites");

        if self.can_auth() {
            ui.check(
                Rect::new(x, my + 56. * s, w, 22. * s),
                "add.auth",
                "Use HTTP Basic authentication for this HTTPS address",
                self.auth,
            );
        } else if !routes.note.is_empty() {
            ui.label(
                Rect::new(x + 2., my + 56. * s, w - 4., 22. * s),
                &routes.note,
            );
        }

        if self.auth && self.can_auth() {
            let third = (w - 16.) / 3.;
            ui.editor(
                self,
                NAME,
                Rect::new(x, my + 82. * s, third, 30. * s),
                "File name (optional)",
            );
            ui.editor(
                self,
                USER,
                Rect::new(x + 8. + third, my + 82. * s, third, 30. * s),
                "User name",
            );
            ui.editor(
                self,
                PASSWORD,
                Rect::new(x + 16. + 2. * third, my + 82. * s, third, 30. * s),
                "Password",
            );
        } else if self.rows.first().is_none_or(|r| r.via.direct()) {
            ui.editor(
                self,
                NAME,
                Rect::new(x, my + 82. * s, w, 30. * s),
                "File name (optional)",
            );
        }

        let picker_y = my + 140. * s;
        let routing = self.can_single_route() && w >= 540.;
        let folder_w = if routing { 143. } else { 200. };
        let mode_w = if routing { 109. } else { 150. };
        let queue_x = x + folder_w + mode_w + 16.;
        ui.select(
            Rect::new(x, picker_y, folder_w, 30. * s),
            "add.folders",
            "Folders",
            if self.single_folder || self.value(DEST).is_some() {
                "Single folder"
            } else {
                "Auto category folders"
            },
        );
        ui.select(
            Rect::new(x + folder_w + 8., picker_y, mode_w, 30. * s),
            "add.mode",
            "Start",
            if self.later {
                "Download later"
            } else {
                "Start now"
            },
        );
        ui.select(
            Rect::new(
                queue_x,
                picker_y,
                if routing { 106. } else { 150. },
                30. * s,
            ),
            if self.queues.len() > 1 {
                "add.queue"
            } else {
                ""
            },
            "Queue",
            self.queues
                .get(self.queue)
                .map_or("Default queue", |q| q.name.as_str()),
        );

        if routing {
            let row = &self.rows[0];
            let left = queue_x + 114.;
            ui.select(
                Rect::new(left, picker_y, x + w - left, 30. * s),
                "add.route.0",
                "Routing",
                if row.only_if_cached {
                    "TorBox if cached"
                } else if row.via.remote() {
                    "TorBox"
                } else {
                    "Direct only"
                },
            );
        }
        let policy_y = my + 198. * s;
        ui.select(
            Rect::new(x, policy_y, 220., 30. * s),
            "add.policy",
            "If a file exists",
            [
                "Rename the new file",
                "Overwrite existing file",
                "Fail the new download",
            ][self.policy],
        );
        ui.select(
            Rect::new(x + 228., policy_y, 116., 30. * s),
            "add.category",
            "Category",
            &self.categories[self.category].1,
        );
        ui.button(
            Rect::new(x + 348., policy_y, 30., 30. * s),
            "add.review.category",
            "+",
            false,
        );
        ui.editor(
            self,
            DESCRIPTION,
            Rect::new(x + 386., policy_y, w - 386., 30. * s),
            "Description (optional)",
        );

        let strip_y = my + 236. * s;
        ui.check(
            Rect::new(x, strip_y, 246., 24. * s),
            "add.skip",
            if self.rows.iter().any(|r| r.allow_duplicate) {
                "Skip other URLs already in the list"
            } else {
                "Skip URLs that are already in the list"
            },
            self.skip,
        );
        if self.rows.first().is_none_or(|r| r.via.direct()) {
            ui.button(
                Rect::new(x + 256., strip_y, (w - 256.).clamp(120., 210.), 24. * s),
                "add.review.open",
                "Provider / passwords…",
                false,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_text::Bitmap;
    use mdshared_ui::gfx::{Gfx, Painter};

    const MAGNET: &str =
        "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=SampleFilm.mkv";
    const WEB: &str = "https://files.test/archive.zip";
    const ROUTES: &[&str] = &["torrents", "remoteOrdinaryWeb"];

    fn render(add: &mut Add, w: u32, h: u32, dark: bool) -> Vec<(String, Rect)> {
        let mut gfx = Gfx::new();
        let mut bmp = Bitmap::new(w, h);
        let bounds = Rect::new(0., 0., w as f32, h as f32);
        let mut hits = Vec::new();
        let mut p = Painter::new(&mut bmp, &mut gfx, 1.);
        draw(&mut p, bounds, add, dark, &mut |r, id| {
            hits.push((id.to_owned(), r));
        });
        hits
    }

    fn rects_overlap(a: Rect, b: Rect) -> bool {
        a.x + 0.5 < b.right()
            && b.x + 0.5 < a.right()
            && a.y + 0.5 < b.bottom()
            && b.y + 0.5 < a.bottom()
    }

    fn assert_no_overlap(items: &[(String, Rect)]) {
        for (i, (id_a, a)) in items.iter().enumerate() {
            for (id_b, b) in &items[i + 1..] {
                assert!(
                    !rects_overlap(*a, *b),
                    "overlapping rects: {id_a} ({a:?}) and {id_b} ({b:?})"
                );
            }
        }
    }

    fn classify_single(input: &str, reply: Value) -> Add {
        let mut a = Add::default();
        a.set_route_capabilities(&json!({"capabilities": ROUTES}));
        a.update_settings(&json!({"revision": 1, "torrentsEnabled": true}));
        a.set_provider_configured(true);
        a.set_links(input);
        a.action("add.review.open");
        assert_eq!(a.action("add.review.check").unwrap().0, "remote.classify");
        a.reply("remote.classifyResult", &reply);
        a.action("add.review.done");
        a
    }

    #[test]
    fn space_budget_counts_remaining_bytes_only_and_keeps_unknowns_explicit() {
        let mut a = Add::default();
        a.update_jobs(&[
            json!({"destinationDirectory":"C:/out","totalBytes":100,"receivedBytes":65,"state":"paused"}),
            json!({"destinationDirectory":"C:/out","totalBytes":90,"state":"completed"}),
            json!({"destinationDirectory":"C:/out","totalBytes":90,"state":"cancelled"}),
            json!({"destinationDirectory":"C:/out","state":"queued"}),
            json!({"destinationDirectory":"D:/else","totalBytes":90,"receivedBytes":0,"state":"queued"}),
        ]);
        assert_eq!(a.unfinished[&folder_key(r"c:\OUT\")], (35, 1));
        assert_eq!(a.unfinished[&folder_key(r"D:\else")], (90, 0));
        assert_ne!(folder_key("/data/Files"), folder_key("/data/files"));
        a.update_jobs(&[]);
        assert!(a.unfinished.is_empty());
    }

    #[test]
    fn compact_first_step_renders_prominent_routes_summary_and_more_without_overlap() {
        let mut add = classify_single(
            WEB,
            json!({"ok": true, "kind": "ordinaryLink", "checkIncomplete": false, "webProvider":"torbox","webAccountRevision": "r1"}),
        );
        add.reply(
            "jobs.snapshot",
            &json!({
                "jobs": [],
                "settings": {
                    "defaultDownloadDirectory": r"C:\Downloads",
                    "defaultQueueId": 1,
                    "queues": [
                        {"id": 1, "name": "Main", "generation": "g1"},
                        {"id": 2, "name": "Overnight", "generation": "g2"}
                    ]
                }
            }),
        );
        assert!(!add.single_expanded());

        for (w, h, dark) in [(1280, 720, true), (700, 528, false)] {
            let hits = render(&mut add, w, h, dark);
            assert_no_overlap(&hits);
            for required in [
                "add.routeLocal",
                "add.routeTorbox",
                "add.row.0",
                "add.check",
                "add.advanced",
                "add.start",
                "add.later",
                "add.cancel",
            ] {
                assert!(
                    hits.iter().any(|(id, _)| id == required),
                    "missing {required} at {w}x{h}"
                );
            }
            for hidden in [
                "add.browse",
                "add.favorites",
                "add.folders",
                "add.mode",
                "add.queue",
                "add.policy",
                "add.category",
                "add.review.category",
                "add.skip",
                "add.auth",
            ] {
                assert!(
                    !hits.iter().any(|(id, _)| id == hidden),
                    "{hidden} should be collapsed under More options"
                );
            }
            assert_eq!(add.fields[DEST].bounds.w, 0.);
            assert_eq!(add.fields[NAME].bounds.w, 0.);
            assert_eq!(add.fields[DESCRIPTION].bounds.w, 0.);
            let local = hits
                .iter()
                .find(|(id, _)| id == "add.routeLocal")
                .unwrap()
                .1;
            let cloud = hits
                .iter()
                .find(|(id, _)| id == "add.routeTorbox")
                .unwrap()
                .1;
            assert!(
                local.w >= 260. && local.h >= 40.,
                "prominent local card: {local:?}"
            );
            assert!(
                cloud.w >= 260. && cloud.h >= 40.,
                "prominent cloud card: {cloud:?}"
            );
            assert_eq!(local.y, cloud.y);
            let cancel = hits.iter().find(|(id, _)| id == "add.cancel").unwrap().1;
            assert!(cancel.bottom() <= h as f32 - 28.);
        }
        let (summary, warn) = add.destination_summary();
        assert_eq!(summary, r"Main · C:\Downloads");
        assert!(!warn);
    }

    #[test]
    fn more_and_less_preserve_all_controls_without_overlap_and_update_summary() {
        let mut add = Add::default();
        add.reply(
            "jobs.snapshot",
            &json!({
                "jobs": [],
                "settings": {
                    "defaultDownloadDirectory": r"C:\Downloads",
                    "defaultQueueId": 1,
                    "queues": [
                        {"id": 1, "name": "Main", "generation": "g1"},
                        {"id": 2, "name": "Overnight", "generation": "g2"}
                    ]
                }
            }),
        );
        add.set_links(WEB);
        assert!(!add.single_expanded());
        add.action("add.advanced");
        assert!(add.single_expanded());

        for (w, h) in [(1280, 720), (700, 528)] {
            let hits = render(&mut add, w, h, true);
            let mut all_rects = hits.clone();
            for (name, idx) in [("DEST", DEST), ("NAME", NAME), ("DESCRIPTION", DESCRIPTION)] {
                let r = add.fields[idx].bounds;
                assert!(r.w > 80. && r.h >= 20., "{name} missing at {w}x{h}: {r:?}");
                all_rects.push((format!("editor.{name}"), r));
            }
            assert_no_overlap(&all_rects);
            for required in [
                "add.row.0",
                "add.check",
                "add.advanced",
                "add.space",
                "add.browse",
                "add.favorites",
                "add.auth",
                "add.folders",
                "add.mode",
                "add.queue",
                "add.policy",
                "add.category",
                "add.review.category",
                "add.skip",
                "add.review.open",
                "add.start",
                "add.later",
                "add.cancel",
            ] {
                assert!(
                    hits.iter().any(|(id, _)| id == required),
                    "missing {required} in expanded view at {w}x{h}"
                );
            }
        }

        // Modify options while expanded, measure space, then collapse back to compact view.
        add.action("add.queue");
        add.action("add.mode");
        add.action("add.policy");
        add.action("add.category");
        assert_eq!(add.action("add.space").unwrap().0, "folders.space");
        add.reply(
            "folders.spaceResult",
            &json!({"ok": true, "folders": [{"path": r"C:\Downloads", "freeBytes": 1024, "totalBytes": 4096}]}),
        );
        add.choices.needed = Some(2048);
        add.focus = NAME;
        add.action("add.advanced");
        assert!(!add.single_expanded());
        assert_eq!(add.focus, 0);
        assert_eq!(add.control.as_deref(), Some("add.advanced"));
        let (summary, warn) = add.destination_summary();
        assert!(warn, "short free space must flag warning: {summary}");
        assert!(summary.contains("Overnight"));
        assert!(summary.contains(r"C:\Downloads"));
        assert!(summary.contains("Not enough space"));
        assert!(summary.contains("Download later"));
        assert!(summary.contains("Overwrite"));
        assert!(summary.contains("Compressed"));
    }

    #[test]
    fn compact_summary_reserves_known_size_beside_long_names_and_file_controls() {
        let name = format!("Summit+{}.mkv", "timelapse".repeat(30));
        let mut add = classify_single(
            &MAGNET.replace("SampleFilm.mkv", &name),
            json!({
                "ok": true, "kind": "magnet", "provider": "torbox",
                "providerName": "TorBox", "cached": true,
                "files": [{"fileId":"1", "relativePath":"film.mkv", "size":3422552064_u64,
                           "selectable":true}]
            }),
        );
        assert_eq!(
            add.single_display_name(&add.rows[0]),
            name.replace('+', " ")
        );
        let hits = render(&mut add, 1280, 720, true);
        assert_no_overlap(&hits);
        let hit = |key: &str| hits.iter().find(|(id, _)| id == key).unwrap().1;
        let row = hit("add.row.0");
        let files = hit("add.review.open");
        assert_eq!(row.cy(), files.cy());
        assert!(row.h <= 34. && row.right() <= files.x);
        assert!(hit("add.routeTorbox").right() - files.right() > 48.);
        add.action("add.review.open");
        add.action("add.review.files.open");
        let hits = render(&mut add, 1280, 720, true);
        assert!(hits.iter().any(|(id, _)| id == "add.review.files.done"));
    }

    #[test]
    fn routing_menu_does_not_approve_uncached_fallback() {
        let mut add = classify_single(
            MAGNET,
            json!({"ok":true,"kind":"magnet","cached":true,"providerName":"TorBox"}),
        );
        add.action("add.advanced");
        assert!(
            render(&mut add, 1280, 800, false)
                .iter()
                .any(|(id, _)| id == "add.route.0")
        );
        add.action("add.route.0");
        add.action("add.choice.2");
        let (kind, body) = add.action("add.start").unwrap();
        assert_eq!(kind, "remote.add");
        assert_eq!(body["approveUncached"], false);
    }

    #[test]
    fn compact_magnet_cards_open_existing_local_or_provider_review_without_submitting() {
        let mut add = Add::default();
        add.set_route_capabilities(&json!({"capabilities": ROUTES}));
        add.set_provider_configured(true);
        add.set_links(MAGNET);
        let hits = render(&mut add, 1280, 720, false);
        for key in ["add.torrent.0", "add.review.open"] {
            assert_eq!(hits.iter().filter(|(id, _)| id == key).count(), 1);
        }
        assert!(add.action("add.review.open").is_none());
        assert!(add.action("add.next").is_none());
        assert_eq!(add.action("add.review.check").unwrap().0, "remote.classify");
    }

    #[test]
    fn route_cards_switch_web_and_magnet_with_real_cache_only_and_no_extra_probing() {
        // 1. Unchecked link with provider configured: never probes automatically, never fakes cache.
        let mut unchecked = Add::default();
        unchecked.set_route_capabilities(&json!({"capabilities": ROUTES}));
        unchecked.set_provider_configured(true);
        unchecked.set_links(WEB);
        assert!(unchecked.action("add.next").is_none());
        let routes = unchecked.single_routes();
        assert!(!routes.local.enabled && !routes.cloud.enabled);
        assert!(!routes.cloud.cached);
        assert_eq!(routes.cloud.hint, "Not checked yet");
        assert!(unchecked.action("add.routeTorbox").is_none());
        assert!(unchecked.rows[0].via == Route::Plain);

        // 2. Checked ordinary web link: never fakes cached, switches directly between This PC and TorBox.
        let mut web = classify_single(
            WEB,
            json!({"ok": true, "kind": "ordinaryLink", "checkIncomplete": false, "webProvider":"torbox","webAccountRevision": "rev"}),
        );
        let r0 = web.single_routes();
        assert!(r0.local.pressed && r0.local.enabled);
        assert!(!r0.cloud.pressed && r0.cloud.enabled && !r0.cloud.cached);
        assert_eq!(r0.cloud.hint, "Cache unknown");
        web.choices.needed = Some(1234);
        web.choices.metadata_name = Some("old.zip".into());
        assert!(web.action("add.routeTorbox").is_none());
        assert!(web.single_needed().is_none() && web.choices.metadata_name.is_none());
        assert!(web.action("add.next").is_none());
        assert!(web.rows[0].via == Route::TorBoxWeb);
        let r1 = web.single_routes();
        assert!(!r1.local.pressed && r1.cloud.pressed && !r1.cloud.cached);
        assert!(web.action("add.routeLocal").is_none());
        assert!(web.rows[0].via == Route::Direct);
        assert!(web.action("add.routeTorbox").is_none());
        let (kind, body) = web.action("add.start").unwrap();
        assert_eq!(kind, "remote.add");
        assert_eq!(body["webProvider"], "torbox");
        assert_eq!(body["expectedWebAccount"], "rev");

        // 3. Checked cached magnet: green cached state, switching to local & back preserves fileIds.
        let cached = json!({
            "ok": true,
            "kind": "magnet",
            "provider": "torbox",
            "providerName": "TorBox",
            "cached": true,
            "files": [
                {"fileId": "17", "relativePath": "a.mkv", "size": 1024, "selectable": true},
                {"fileId": "23", "relativePath": "b.srt", "size": 64, "selectable": true}
            ]
        });
        let mut mag = classify_single(MAGNET, cached.clone());
        let initial = mag.single_routes();
        assert!(initial.local.pressed && !initial.cloud.pressed && initial.cloud.cached);
        assert!(mag.action("add.routeTorbox").is_none());
        mag.action("add.review.open");
        mag.action("add.review.files.open");
        mag.action("add.review.files.tick:1");
        mag.action("add.review.files.done");
        mag.action("add.review.done");
        let m0 = mag.single_routes();
        assert!(m0.cloud.pressed && m0.cloud.cached && m0.cloud.enabled);
        assert_eq!(m0.cloud.hint, "Cached · ready now");
        assert_eq!(m0.local.hint, "Local torrent engine");
        assert!(m0.note.contains("Ready to download from TorBox"));
        assert!(mag.action("add.routeLocal").is_none());
        let m1 = mag.single_routes();
        assert!(m1.local.pressed && !m1.cloud.pressed && m1.cloud.cached);
        assert!(m1.note.contains("Choose TorBox to use the cached copy"));
        assert!(mag.action("add.routeTorbox").is_none());
        mag.action("add.review.open");
        mag.action("add.review.retry").unwrap();
        mag.reply("remote.classifyResult", &cached);
        mag.action("add.review.done");
        let (kind, body) = mag.action("add.start").unwrap();
        assert_eq!(kind, "remote.add");
        assert_eq!(body["selection"], "chosen");
        assert_eq!(body["fileIds"], json!(["17"]));

        // 4. Uncached & unknown magnet cache states are truthful.
        let uncached = classify_single(
            MAGNET,
            json!({"ok": true, "kind": "magnet", "provider": "torbox", "providerName": "TorBox", "cached": false}),
        );
        let u = uncached.single_routes();
        assert!(u.cloud.pressed && !u.cloud.cached && u.cloud.hint == "Not cached");
        assert!(u.note.contains("must fetch this file first"));

        let unknown = classify_single(
            MAGNET,
            json!({"ok": true, "kind": "magnet", "provider": "torbox", "providerName": "TorBox"}),
        );
        let k = unknown.single_routes();
        assert!(k.cloud.pressed && !k.cloud.cached && k.cloud.hint == "Cache unknown");
    }

    #[test]
    fn managed_auth_duplicate_and_review_guardrails_hold_in_compact_mode() {
        // Managed server: shows server name & URL disclosure, disables routing/auth, never auto-probes.
        let mut managed = Add::default();
        managed.set_provider_configured(true);
        managed.set_route_capabilities(&json!({"capabilities": ROUTES}));
        managed.set_managed("Office NAS");
        managed.set_links("https://example.org/file?sig=secret");
        assert!(managed.action("add.next").is_none());
        let mr = managed.single_routes();
        assert_eq!(mr.local.title, "Office NAS");
        assert!(!mr.local.enabled && !mr.cloud.enabled && !mr.cloud.cached);
        assert!(mr.note.contains("Office NAS") && mr.note.contains("query"));
        let hits = render(&mut managed, 1280, 720, true);
        assert!(
            !hits
                .iter()
                .any(|(id, _)| id == "add.routeTorbox" || id == "add.auth")
        );
        assert!(hits.iter().any(|(id, _)| id == "add.check"));
        assert!(managed.action("add.routeTorbox").is_none());
        assert_eq!(managed.action("add.check").unwrap().0, "remote.classify");

        // HTTP Basic auth: expands More options when enabled, blocks TorBox routing, re-expands on bad submit.
        let mut auth = classify_single(
            WEB,
            json!({"ok": true, "kind": "ordinaryLink", "checkIncomplete": false, "webProvider":"torbox","webAccountRevision": "r1"}),
        );
        assert!(auth.can_single_route());
        auth.action("add.auth");
        assert!(auth.auth && auth.single_expanded());
        assert!(!auth.can_single_route());
        let ar = auth.single_routes();
        assert!(!ar.cloud.enabled && ar.cloud.hint == "Site login · direct only");
        assert!(ar.note.contains("This PC only"));
        let auth_hits = render(&mut auth, 1280, 720, true);
        assert!(!auth_hits.iter().any(|(id, _)| id == "add.routeTorbox"));
        assert!(auth.fields[USER].bounds.w > 60. && auth.fields[PASSWORD].bounds.w > 60.);
        auth.action("add.advanced");
        assert!(!auth.single_expanded());
        assert!(auth.action("add.start").is_none());
        assert!(
            auth.single_expanded(),
            "invalid auth submit must reveal credential editors"
        );

        // Duplicate: compact view exposes Select existing & add.row.0, blocks routing until opted in.
        let mut dup = Add::default();
        dup.set_route_capabilities(&json!({"capabilities": ROUTES}));
        dup.set_provider_configured(true);
        dup.update_jobs(&[json!({"id": "job-9", "url": WEB, "state": "completed"})]);
        dup.set_links(WEB);
        assert_eq!(dup.action("add.check").unwrap().0, "remote.classify");
        dup.reply(
            "remote.classifyResult",
            &json!({"ok": true, "kind": "ordinaryLink", "checkIncomplete": false, "webProvider":"torbox","webAccountRevision": "r1"}),
        );
        dup.action("add.review.done");
        assert!(!dup.rows[0].selected);
        assert!(!dup.can_single_route());
        let dup_hits = render(&mut dup, 1280, 720, true);
        assert!(dup_hits.iter().any(|(id, _)| id == "add.selectExisting"));
        assert!(dup_hits.iter().any(|(id, _)| id == "add.row.0"));
        assert!(!dup_hits.iter().any(|(id, _)| id == "add.routeTorbox"));
        dup.action("add.row.0");
        assert!(dup.rows[0].selected && dup.can_single_route());
        dup.action("add.routeTorbox");
        assert!(dup.rows[0].via == Route::TorBoxWeb);

        // Review panel opens full-height review controls cleanly and returns to compact on done.
        dup.action("add.review.open");
        let review_hits = render(&mut dup, 1280, 720, true);
        assert!(review_hits.iter().any(|(id, _)| id == "add.review.done"));
        assert!(!review_hits.iter().any(|(id, _)| id == "add.routeTorbox"));
        dup.action("add.review.done");
        assert!(!dup.single_expanded());
        let after_hits = render(&mut dup, 1280, 720, true);
        assert!(after_hits.iter().any(|(id, _)| id == "add.routeTorbox"));
        assert!(after_hits.iter().any(|(id, _)| id == "add.advanced"));
    }
}
