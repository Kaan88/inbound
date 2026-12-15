use super::*;

const ROWS: [&str; 6] = [
    "archive.row0",
    "archive.row1",
    "archive.row2",
    "archive.row3",
    "archive.row4",
    "archive.row5",
];
const UP: &str = "archive.up";
const BACK: &str = "archive.back";
const MORE: &str = "archive.forward";
const REFRESH: &str = "archive.refresh";

#[derive(Default)]
pub(super) struct Picker {
    listing: Value,
    page: usize,
    selected: Option<usize>,
}

impl Picker {
    fn pages(&self) -> usize {
        (count(&self.listing, "folders") + count(&self.listing, "files"))
            .div_ceil(ROWS.len())
            .max(1)
    }

    fn entry(&self, index: usize) -> Option<(bool, &Value)> {
        let folders = count(&self.listing, "folders");
        let folder = index < folders;
        let item = if folder {
            self.listing["folders"].get(index)?
        } else {
            self.listing["files"].get(index - folders)?
        };
        (!text(item, "path").trim().is_empty()).then_some((folder, item))
    }
}

impl Archive {
    pub(super) fn browse(&mut self, path: Option<String>) -> Option<(String, Value)> {
        self.picker.selected = None;
        self.send("folders.browse", json!({"path":path,"files":"archives"}))
    }

    pub(super) fn browse_reply(&mut self, kind: &str, body: &Value) {
        if self.view != View::ServerFiles || !self.remote {
            return;
        }
        if kind == "error" || body["ok"] != true {
            self.notice = body["error"]
                .as_str()
                .or_else(|| body["message"].as_str())
                .unwrap_or("Could not list server archives.")
                .into();
            return;
        }
        self.picker = Picker {
            listing: body.clone(),
            ..Default::default()
        };
        self.focus = if self.picker.entry(0).is_some() {
            ROWS[0]
        } else {
            REFRESH
        };
    }

    // Only use paths from the current Host's listing, never a path in a hit ID.
    pub(super) fn picker_action(&mut self, id: &str) -> Option<(String, Value)> {
        let picker = &mut self.picker;
        match id {
            UP | REFRESH => {
                let key = if id == UP { "parent" } else { "path" };
                let path = picker.listing[key].as_str().map(str::to_owned);
                return self.browse(path);
            }
            BACK | MORE => {
                picker.page = if id == BACK {
                    picker.page.saturating_sub(1)
                } else {
                    (picker.page + 1).min(picker.pages() - 1)
                };
                picker.selected = None;
                self.focus = ROWS[0];
            }
            SUBMIT => {
                let (false, file) = picker.entry(picker.selected?)? else {
                    return None;
                };
                let body = json!({"filePath":file["path"]});
                return self.send("archive.extract", body);
            }
            PASSWORD_FILE => {
                let (false, file) = picker.entry(picker.selected?)? else {
                    return None;
                };
                let path = text(file, "path").to_owned();
                let name = text(file, "name").to_owned();
                self.open_file_password(path, Some(name), None);
            }
            _ => {
                let index = picker.page * ROWS.len() + ROWS.iter().position(|&r| r == id)?;
                let (folder, item) = picker.entry(index)?;
                if folder {
                    let path = text(item, "path").to_owned();
                    return self.browse(Some(path));
                }
                picker.selected = Some(index);
                self.notice.clear();
                self.focus = SUBMIT;
            }
        }
        None
    }

    pub(super) fn draw_picker(&mut self, ui: &mut Ui<'_, '_>, bounds: Rect) {
        let w = bounds.w.min(560.);
        let h = bounds.h.min(426.);
        let panel = Rect::new(bounds.cx() - w / 2., bounds.cy() - h / 2., w, h);
        let x = panel.x + 16.;
        let y = panel.y;
        let width = w - 32.;
        let pal = ui.pal;
        ui.p.shadow(panel, 10., ui.dark);
        ui.p.frame(panel, 10., pal.popup, pal.popup_line);
        ui.p.text(
            Face::Semibold,
            16.,
            x,
            y + 24.,
            "Extract archive on server",
            pal.text,
            width,
        );
        let path = self.picker.listing["path"].as_str();
        ui.p.text(
            Face::Ui,
            12.,
            x,
            y + 56.,
            path.unwrap_or("Server folders"),
            pal.muted,
            width - 150.,
        );
        let has_parent = path.is_some();
        self.button(
            ui,
            Rect::new(x + width - 144., y + 42., 60., 28.),
            UP,
            "Up",
            has_parent,
        );
        self.button(
            ui,
            Rect::new(x + width - 78., y + 42., 78., 28.),
            REFRESH,
            "Refresh",
            true,
        );
        let row_h = (h - 188.) / ROWS.len() as f32;
        for (i, id) in ROWS.iter().enumerate() {
            let index = self.picker.page * ROWS.len() + i;
            if let Some((folder, item)) = self.picker.entry(index) {
                let prefix = if folder {
                    "Folder › "
                } else if self.picker.selected == Some(index) {
                    "✓ "
                } else {
                    ""
                };
                let label = format!("{prefix}{}", text(item, "name"));
                self.button(
                    ui,
                    Rect::new(x, y + 80. + i as f32 * row_h, width, row_h - 4.),
                    id,
                    &label,
                    true,
                );
            }
        }
        let bottom = panel.bottom();
        let status = if self.pending.is_some() {
            "Waiting for the Host…"
        } else if !self.notice.is_empty() {
            &self.notice
        } else if self.picker.listing["truncated"] == true {
            "Only the first folders and archives are shown."
        } else if self.picker.entry(0).is_none() {
            "No folders or archives found."
        } else {
            "Choose an archive. For multipart archives, select the first volume."
        };
        ui.p.text(
            Face::Ui,
            12.,
            x,
            bottom - 85.,
            status,
            if self.notice.is_empty() {
                pal.muted
            } else {
                pal.warn
            },
            width,
        );
        let page = self.picker.page;
        let pages = self.picker.pages();
        let foot = bottom - 46.;
        if pages > 1 {
            self.button(ui, Rect::new(x, foot, 40., 30.), BACK, "‹", page > 0);
            ui.p.text_center(
                Face::Ui,
                12.,
                Rect::new(x + 40., foot, 78., 30.),
                &format!("{} / {pages}", page + 1),
                pal.text,
            );
            self.button(
                ui,
                Rect::new(x + 118., foot, 40., 30.),
                MORE,
                "›",
                page + 1 < pages,
            );
        }
        let right_avail = (width - if pages > 1 { 166. } else { 0. }).max(180.);
        let close_w = 72.;
        let extract_w = ((right_avail - close_w - 16.) * 0.42).clamp(64., 86.);
        let pwd_w = (right_avail - close_w - extract_w - 16.).clamp(72., 116.);
        self.button(
            ui,
            Rect::new(
                x + width - close_w - 8. - extract_w - 8. - pwd_w,
                foot,
                pwd_w,
                30.,
            ),
            PASSWORD_FILE,
            "Set password…",
            self.picker.selected.is_some(),
        );
        self.button(
            ui,
            Rect::new(x + width - close_w - 8. - extract_w, foot, extract_w, 30.),
            SUBMIT,
            "Extract",
            self.picker.selected.is_some(),
        );
        self.button(
            ui,
            Rect::new(x + width - close_w, foot, close_w, 30.),
            CLOSE,
            "Cancel",
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_server_listing_can_supply_a_managed_archive() {
        let mut a = Archive::default();
        a.action(r"archive.file:C:\local.zip");
        a.configure(true, true);
        assert!(a.action(SUBMIT).is_none());
        assert!(a.action(r"archive.file:C:\local.zip").is_none());
        assert!(a.action(r"archive.passwordFile:C:\local.zip").is_none());
        assert!(!a.visible());
        assert_eq!(
            a.action("archive.file"),
            Some((
                "folders.browse".into(),
                json!({"path":null,"files":"archives"})
            ))
        );
        a.reply(
            "folders.browseResult",
            &json!({"ok":true,"folders":[{"name":"data","path":"/data"}]}),
        );
        assert_eq!(
            a.action(ROWS[0]).unwrap().1,
            json!({"path":"/data","files":"archives"})
        );
        a.reply(
            "folders.browseResult",
            &json!({"ok":true,"path":"/data","files":[{"name":"a.zip","path":"/data/a.zip"}]}),
        );
        assert!(a.action(SUBMIT).is_none());
        assert!(a.action(ROWS[0]).is_none());
        assert_eq!(
            a.action(SUBMIT),
            Some(("archive.extract".into(), json!({"filePath":"/data/a.zip"})))
        );
    }

    #[test]
    fn server_picker_reaches_advance_password_only_for_selected_listed_file() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;
        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(640, 480);
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.);
        let mut a = Archive::default();
        a.configure(true, true);
        assert!(a.action("archive.file").is_some());
        a.reply(
            "folders.browseResult",
            &json!({
                "ok":true,
                "path":"/data",
                "folders":[{"name":"sub","path":"/data/sub"}],
                "files":[{"name":"secret.part1.rar","path":"/data/secret.part1.rar"}]
            }),
        );
        // No file selected yet: Set password button disabled and action rejected.
        let mut hits = Vec::new();
        a.draw(&mut p, Rect::new(0., 0., 640., 480.), true, &mut |_, id| {
            hits.push(id.to_owned())
        });
        assert!(!hits.contains(&PASSWORD_FILE.to_owned()));
        assert!(a.action(PASSWORD_FILE).is_none() && a.view == View::ServerFiles);
        // Arbitrary path in command ID stays blocked on remote Host.
        assert!(
            a.action("archive.passwordFile:/data/secret.part1.rar")
                .is_none()
        );
        assert!(a.view == View::ServerFiles);

        // Selecting the listed file enables Set password… and submits exclusive filePath.
        assert!(a.action(ROWS[1]).is_none());
        hits.clear();
        a.draw(&mut p, Rect::new(0., 0., 640., 480.), true, &mut |_, id| {
            hits.push(id.to_owned())
        });
        assert!(hits.contains(&PASSWORD_FILE.to_owned()));
        assert!(a.action(PASSWORD_FILE).is_none() && a.view == View::Password);
        assert!(a.field.field().is_secret());
        a.field.field_mut().set_text("server-secret");
        assert_eq!(
            a.action(SUBMIT),
            Some((
                "archive.setPassword".into(),
                json!({"filePath":"/data/secret.part1.rar","password":"server-secret"})
            ))
        );
        assert!(a.field.is_empty());
    }

    #[test]
    fn cancel_discards_late_listing() {
        let mut a = Archive::default();
        a.configure(true, true);
        a.action("archive.file");
        a.action(CLOSE);
        a.reply(
            "folders.browseResult",
            &json!({"ok":true,"files":[{"path":"/data/a.zip"}]}),
        );
        assert!(!a.visible() && a.picker.listing.is_null());
        assert!(a.action("archive.file").is_some());
    }
}
