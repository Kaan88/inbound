//! Remote-only, in-memory preview. The shell checks replyTo and connection generation;
//! the Host echoes the leaf, but not the endpoint, folder or listing revision.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use mdshared_text::image::{self as raster, Format, Image, Limits};
use mdshared_ui::{gfx::Wrap, picture::Picture};
use std::{io::Cursor, ops::Range};

const MAX_BYTES: usize = 2 * 1024 * 1024;
const TEXT_BYTES: usize = 32 * 1024;
const LIMITS: Limits = Limits::new(8192, 8_000_000);
const INVALID: &str = "Could not read this preview. Refresh and try again.";

pub(in crate::sites) struct Preview {
    left: bool,
    endpoint: Value,
    path: String,
    listing: String,
    entry: Value,
    content: Content,
}

enum Content {
    Message(String),
    Text {
        plain: String,
        partial: bool,
        layout: (f32, f32),
        lines: Vec<Range<usize>>,
    },
    Decoding(mpsc::Receiver<Option<Image>>),
    Image(Picture),
}

impl Sites {
    fn preview_entry(&self, left: bool) -> Option<(&Value, &Pane, &Value)> {
        let (site, pane) = self.remote_side(left)?;
        if !self.visible
            || !self.enabled()
            || !self.review_supported(site)
            || pane.listing.trim().is_empty()
            || self.id().is_empty()
            || !pane.ready
            || pane.picked.len() != 1
            || !pane.path.starts_with('/')
            || pane.path.contains(['\\', '\0'])
            || pane.path.split('/').any(|part| matches!(part, "." | ".."))
        {
            return None;
        }
        let entry = pane.items.get(*pane.picked.first()?)?;
        (entry["isFolder"] == false && leaf(name(entry))).then_some((site, pane, entry))
    }

    pub(in crate::sites) fn can_preview(&self) -> bool {
        self.can_preview_side(false)
    }

    pub(in crate::sites) fn can_preview_side(&self, left: bool) -> bool {
        !self.modal()
            && self.pending.is_none()
            && self.queue.is_empty()
            && self.preview_entry(left).is_some()
    }

    pub(in crate::sites) fn start_preview(&mut self) {
        self.start_preview_side(false);
    }

    pub(in crate::sites) fn start_preview_side(&mut self, left: bool) {
        if !self.can_preview_side(left) {
            return;
        }
        let (site, pane, entry) = self.preview_entry(left).unwrap();
        let path = join(&pane.path, name(entry));
        let req = json!({"id":site["id"],"path":path,"maxBytes":MAX_BYTES,
            "expectedRevision":site["revision"],"listing":pane.listing});
        self.preview = Some(Preview {
            left,
            endpoint: identity(site),
            path,
            listing: pane.listing.clone(),
            entry: entry.clone(),
            content: Content::Message("Loading preview…".into()),
        });
        self.notice.clear();
        self.dialog = Dialog::Info;
        self.page = 0;
        self.last_page = 0;
        self.push("sites.preview", req);
    }

    pub(in crate::sites) fn left_preview(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| p.left)
    }

    pub(in crate::sites) fn preview_key(&mut self, event: &Event) -> bool {
        let Event::Key(key) = event else { return false };
        if !key.mods.none() {
            return false;
        }
        if self.preview.is_some() {
            match key.name {
                Some(KeyName::PageDown | KeyName::Down | KeyName::Right) => {
                    self.page = self.page.saturating_add(1).min(self.last_page)
                }
                Some(KeyName::PageUp | KeyName::Up | KeyName::Left) => {
                    self.page = self.page.saturating_sub(1)
                }
                Some(KeyName::Home) => self.page = 0,
                Some(KeyName::End) => self.page = self.last_page,
                _ => return false, // Escape goes through sites.cancel, including in flight.
            }
        } else if key.name == Some(KeyName::Space) && !key.repeat {
            let left = self.left_focused();
            if !self.can_preview_side(left) {
                return false;
            }
            // screen_input drains next_command after a handled event.
            self.start_preview_side(left);
        } else {
            return false;
        }
        true
    }

    fn preview_current(&self) -> bool {
        self.dialog == Dialog::Info
            && self.preview.as_ref().is_some_and(|p| {
                self.preview_entry(p.left)
                    .is_some_and(|(site, pane, entry)| {
                        entry == &p.entry
                            && pane.listing == p.listing
                            && join(&pane.path, name(entry)) == p.path
                            && identity(site) == p.endpoint
                    })
            })
    }

    pub(in crate::sites) fn preview_request_current(&self, req: &Value) -> bool {
        self.preview_current()
            && self.preview.as_ref().is_some_and(|p| {
                req["path"] == p.path
                    && req["maxBytes"] == MAX_BYTES
                    && req["listing"] == p.listing
                    && self.remote_side(p.left).is_some_and(|(site, _)| {
                        req["id"] == site["id"] && req["expectedRevision"] == site["revision"]
                    })
            })
    }

    pub(in crate::sites) fn preview_reply(&mut self, kind: &str, req: &Value, body: &Value) {
        if self.preview.is_none() {
            return;
        }
        if !self.preview_request_current(req) {
            self.reset_dialog();
            self.notice = "Selection changed. Select the file again.".into();
            return;
        }
        let p = self.preview.as_mut().unwrap();
        p.content = if kind != "sites.previewResult" {
            Content::Message(INVALID.into())
        } else if body["ok"] == false {
            message(body, INVALID)
        } else if body["ok"] != true
            || name(body) != name(&p.entry)
            || matches!((body["size"].as_u64(), p.entry["size"].as_u64()), (Some(a), Some(b)) if a != b)
        {
            Content::Message("File changed. Refresh before previewing.".into())
        } else {
            content(body).unwrap_or_else(|| Content::Message(INVALID.into()))
        };
    }

    pub(in crate::sites) fn preview_pending(&self) -> bool {
        matches!(
            self.preview.as_ref().map(|p| &p.content),
            Some(Content::Decoding(_))
        )
    }

    pub(in crate::sites) fn poll_preview(&mut self) -> bool {
        let Some(p) = &mut self.preview else {
            return false;
        };
        let Content::Decoding(rx) = &p.content else {
            return false;
        };
        p.content = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return false,
            Ok(Some(image)) => Content::Image(Picture::new(image)),
            _ => Content::Message(
                "The image is damaged, unsupported or too large to preview.".into(),
            ),
        };
        true
    }
}

fn clean(c: char) -> char {
    if c.is_control()
        || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    {
        '\u{fffd}'
    } else {
        c
    }
}

fn message(body: &Value, fallback: &str) -> Content {
    let msg = text(body, "message").trim();
    Content::Message(
        if msg.is_empty() { fallback } else { msg }
            .chars()
            .take(256)
            .map(clean)
            .collect(),
    )
}

fn content(body: &Value) -> Option<Content> {
    let kind = text(body, "kind");
    let partial = body["truncated"].as_bool()?;
    if kind == "none" || (kind == "image" && partial) {
        return Some(message(body, "No preview is available for this file."));
    }
    let encoded = body["data"].as_str()?;
    if encoded.len() > MAX_BYTES.div_ceil(3) * 4 {
        return None;
    }
    let bytes = STANDARD.decode(encoded).ok()?;
    let size = body["size"].as_i64()?;
    if bytes.len() > MAX_BYTES
        || size < -1
        || (!partial && size >= 0 && size != bytes.len() as i64)
        || (partial && (bytes.len() != MAX_BYTES || (size >= 0 && size <= MAX_BYTES as i64)))
    {
        return None;
    }
    let mime = text(body, "mimeType");
    if kind == "text" && mime == "text/plain" && !bytes.contains(&0) {
        if bytes.is_empty() {
            return Some(Content::Message("The file is empty.".into()));
        }
        let sample = String::from_utf8_lossy(&bytes[..bytes.len().min(TEXT_BYTES)]);
        let plain = sample
            .trim_start_matches('\u{feff}')
            .replace("\r\n", "\n")
            .chars()
            .map(|c| match c {
                '\r' | '\n' => '\n',
                '\t' => ' ',
                _ => clean(c),
            })
            .collect();
        return Some(Content::Text {
            plain,
            partial: partial || bytes.len() > TEXT_BYTES,
            layout: (0., 0.),
            lines: vec![],
        });
    }
    let format = raster::sniff(&bytes);
    if kind != "image"
        || !matches!(
            (format, mime),
            (Format::Png, "image/png")
                | (Format::Jpeg, "image/jpeg")
                | (Format::Gif, "image/gif")
                | (Format::WebP, "image/webp")
                | (Format::Bmp, "image/bmp")
        )
    {
        return None;
    }
    // Each dialog owns its receiver. Closing it drops even a late result for the same path.
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("remote-preview".into())
        .spawn(move || {
            // Rapid cancellation must not accumulate full-size decodes.
            static DECODER: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let Ok(_guard) = DECODER.try_lock() else {
                return;
            };
            let _ = tx.send(decode(&bytes, format));
        })
        .ok()?;
    Some(Content::Decoding(rx))
}

fn decode(bytes: &[u8], format: Format) -> Option<Image> {
    use image::{ImageFormat, ImageReader};
    let codec = match format {
        Format::Png | Format::Jpeg => return raster::decode(bytes, LIMITS).ok(),
        Format::Gif => ImageFormat::Gif,
        Format::WebP => ImageFormat::WebP,
        Format::Bmp => ImageFormat::Bmp,
        _ => return None,
    };
    let reader = || ImageReader::with_format(Cursor::new(bytes), codec);
    let (w, h) = reader().into_dimensions().ok()?;
    if !LIMITS.allows(w, h) {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(w);
    limits.max_image_height = Some(h);
    limits.max_alloc = Some(64 * 1024 * 1024);
    let mut input = reader();
    input.limits(limits);
    Image::new(w, h, input.decode().ok()?.into_rgba8().into_raw())
}

impl Ui<'_, '_> {
    pub(super) fn preview_dialog(&mut self, s: &mut Sites, b: Rect) {
        if !s.preview_current() {
            s.reset_dialog();
            return;
        }
        let mut preview = s.preview.take().unwrap();
        let title: String = name(&preview.entry).chars().take(256).map(clean).collect();
        self.active = true; // Close remains available while the Host is reading.
        let panel = self.review_panel(
            b,
            b.w.min(760.),
            b.h.min(590.),
            &format!("Preview · {title}"),
        );
        let area = r(panel.x + 19., panel.y + 69., panel.w - 38., panel.h - 138.);
        let clip = self.p.clip(area);
        let mut note = String::new();
        match &mut preview.content {
            Content::Message(msg) => self.lines(s, area, std::slice::from_ref(msg)),
            Content::Decoding(_) => self.label(area, "Reading image…", self.pal.muted),
            Content::Image(pic) => {
                let (w, h) = pic.size();
                let scale = (area.w / w as f32).min(area.h / h as f32).min(1.);
                let (dw, dh) = (w as f32 * scale, h as f32 * scale);
                pic.draw(
                    self.p,
                    r(area.cx() - dw / 2., area.cy() - dh / 2., dw, dh),
                    0.,
                    1.,
                );
                note = format!("{w} × {h}");
            }
            Content::Text {
                plain,
                partial,
                layout,
                lines,
            } => {
                if *layout != (area.w, self.p.scale) {
                    *lines = self
                        .p
                        .paragraph_lines_wrapped(
                            Face::Mono,
                            13.,
                            area.w,
                            plain,
                            self.pal.text,
                            Wrap::Anywhere,
                        )
                        .into_iter()
                        .map(|line| line.range)
                        .collect();
                    *layout = (area.w, self.p.scale);
                }
                let n = page_size(area.h, 20.);
                s.last_page = lines.len().saturating_sub(1) / n;
                s.page = s.page.min(s.last_page);
                for (i, line) in lines.iter().skip(s.page * n).take(n).enumerate() {
                    self.p.text(
                        Face::Mono,
                        13.,
                        area.x,
                        area.y + 10. + i as f32 * 20.,
                        plain[line.clone()].trim_end_matches('\n'),
                        self.pal.text,
                        area.w,
                    );
                }
                if *partial {
                    note = "Showing the start of the file".into();
                }
            }
        }
        self.p.restore(clip);
        s.preview = Some(preview);
        let y = panel.bottom() - 43.;
        let mut x = area.x;
        if s.last_page > 0 {
            self.btn(
                r(x, y, 34., 30.),
                if s.page > 0 { "prev" } else { "" },
                "‹",
                false,
            );
            self.p.text_center(
                Face::Ui,
                12.,
                r(x + 34., y, 90., 30.),
                &format!("{} / {}", s.page + 1, s.last_page + 1),
                self.pal.text,
            );
            self.btn(
                r(x + 124., y, 34., 30.),
                if s.page < s.last_page { "forward" } else { "" },
                "›",
                false,
            );
            x += 168.;
        }
        self.label(r(x, y, area.right() - x - 100., 30.), &note, self.pal.muted);
        self.btn(r(area.right() - 90., y, 90., 30.), "cancel", "Close", true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selected() -> Sites {
        Sites {
            visible: true,
            hello: json!({"capabilities":["sites","sitesReviewGuard"]}),
            site: json!({"id":"s","host":"original","revision":"11111111111111111111111111111111"}),
            remote: Pane {
                path: "/docs".into(),
                ready: true,
                listing: "revision".into(),
                items: vec![json!({"name":"a.txt","isFolder":false,"size":3})],
                picked: BTreeSet::from([0]),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn reply() -> Value {
        json!({"ok":true,"name":"a.txt","kind":"text","mimeType":"text/plain",
            "size":3,"truncated":false,"data":"YWJj"})
    }

    #[test]
    fn only_one_remote_leaf_can_request_a_preview() {
        let mut s = selected();
        for bad in [
            json!({"name":"dir","isFolder":true}),
            json!({"name":"../a","isFolder":false}),
            json!({"name":"unknown"}),
        ] {
            s.remote.items[0] = bad;
            assert!(s.action("sites.preview").is_none());
        }
        let mut s = selected();
        s.remote.picked.insert(1);
        assert!(s.action("sites.preview").is_none());
        s.remote.picked.remove(&1);
        let (op, req) = s.action("sites.preview").unwrap();
        assert_eq!(op, "sites.preview");
        assert_eq!(
            req,
            json!({"id":"s","path":"/docs/a.txt","maxBytes":2097152,
                "listing":"revision","expectedRevision":"11111111111111111111111111111111"})
        );
        s.reply("sites.previewResult", &reply());
        assert!(
            matches!(&s.preview.unwrap().content, Content::Text { plain, partial:false, .. } if plain == "abc")
        );
    }

    #[test]
    fn space_opens_a_cancellable_modal_and_unicode_text_pages() {
        let mut s = selected();
        let sample = "İstanbul\n".repeat(80);
        s.remote.items[0]["size"] = json!(sample.len());
        let key = |name| {
            Event::Key(mdshared_ui::host::KeyPress {
                name: Some(name),
                mods: Default::default(),
                text: None,
                repeat: false,
            })
        };
        assert!(s.preview_key(&key(KeyName::Space)));
        assert_eq!(s.next_command().unwrap().0, "sites.preview");
        let mut bitmap = mdshared_text::Bitmap::new(900, 600);
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut painter = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut draw = |s: &mut Sites| {
            let mut hits = Vec::new();
            s.draw(&mut painter, r(0., 0., 900., 600.), true, &mut |_, id| {
                hits.push(id.to_owned())
            });
            hits
        };
        let loading = draw(&mut s);
        assert!(!loading.is_empty() && loading.iter().all(|id| id == "sites.cancel"));
        let mut result = reply();
        result["size"] = json!(sample.len());
        result["data"] = json!(STANDARD.encode(sample));
        s.reply("sites.previewResult", &result);
        assert!(draw(&mut s).iter().any(|id| id == "sites.forward"));
        assert!(s.preview_key(&key(KeyName::End)));
        assert!(s.page > 0 && s.page == s.last_page);
        assert!(draw(&mut s).iter().any(|id| id == "sites.prev"));
    }

    #[test]
    fn stale_or_cancelled_replies_cannot_reopen_or_retarget() {
        for change in 0..6 {
            let mut s = selected();
            s.action("sites.preview").unwrap();
            match change {
                0 => s.site["host"] = json!("new"),
                1 => s.remote.path = "/elsewhere".into(),
                2 => s.remote.listing.clear(),
                3 => s.remote.picked.clear(),
                4 => s.remote.items[0]["modified"] = json!("changed"),
                _ => {
                    s.action("sites.cancel");
                }
            }
            s.reply("sites.previewResult", &reply());
            assert!(s.preview.is_none() && !s.modal());
        }
    }

    #[test]
    fn rejects_unrelated_or_malformed_payloads() {
        for (kind, key, value) in [
            ("sites.browseResult", "name", json!("a.txt")),
            ("sites.previewResult", "name", json!("b.txt")),
            ("sites.previewResult", "size", json!(4)),
            ("sites.previewResult", "mimeType", json!("text/html")),
            ("sites.previewResult", "data", json!("!!!!")),
            ("sites.previewResult", "data", json!("AAAA")),
        ] {
            let mut s = selected();
            s.action("sites.preview").unwrap();
            let mut result = reply();
            result[key] = value;
            s.reply(kind, &result);
            assert!(matches!(s.preview.unwrap().content, Content::Message(_)));
        }
    }

    #[test]
    fn bounds_plain_text_and_never_renders_markup() {
        let mut result = reply();
        for bytes in [TEXT_BYTES + 1, MAX_BYTES, MAX_BYTES + 1] {
            result["data"] = json!(STANDARD.encode(vec![b'a'; bytes]));
            result["size"] = json!(-1);
            result["truncated"] = json!(bytes == MAX_BYTES);
            if bytes > MAX_BYTES {
                assert!(content(&result).is_none());
            } else {
                assert!(
                    matches!(content(&result), Some(Content::Text { plain, partial:true, .. }) if plain.len() == TEXT_BYTES)
                );
            }
        }
        result["truncated"] = json!(false);
        result["data"] = json!(STANDARD.encode("<svg>\u{202e}\r\n"));
        assert!(
            matches!(content(&result), Some(Content::Text { plain, .. }) if plain == "<svg>�\n")
        );
        result["kind"] = json!("image");
        result["mimeType"] = json!("image/png");
        assert!(content(&result).is_none());
    }

    #[test]
    fn png_must_match_signature_and_be_complete() {
        let pixel = Image::new(1, 1, vec![255, 0, 0, 255]).unwrap();
        let png = raster::encode_png(&pixel);
        let mut body = json!({"kind":"image","mimeType":"image/png","size":png.len(),
            "truncated":false,"data":STANDARD.encode(png)});
        let Some(Content::Decoding(rx)) = content(&body) else {
            panic!("PNG refused")
        };
        assert_eq!(rx.recv().unwrap(), Some(pixel));
        body["mimeType"] = json!("image/jpeg");
        assert!(content(&body).is_none());
        body["truncated"] = json!(true);
        body["data"] = Value::Null;
        assert!(matches!(content(&body), Some(Content::Message(_))));
    }
}
