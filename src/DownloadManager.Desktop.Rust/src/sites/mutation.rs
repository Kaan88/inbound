use super::*;

// Contracts.SiteNameRules applies to a new remote name, not a local path.
// In particular a backslash is literal on SFTP, and .NET counts UTF-16 units.
fn name_problem(value: &str) -> Option<&'static str> {
    if value.trim().is_empty() {
        Some("Type a name.")
    } else if value.encode_utf16().count() > 255 {
        Some("That name is too long (255 characters at most).")
    } else if matches!(value, "." | "..") {
        Some("That name can't be used.")
    } else if value.contains('/') {
        Some("A name can't hold a slash (/).")
    } else if value.chars().any(char::is_control) {
        Some("That name holds a character that can't be used.")
    } else {
        None
    }
}

impl Sites {
    pub(super) fn start_mkdir(&mut self) {
        // Like ShownNames, include every loaded row, even filtered-out files.
        let taken: std::collections::HashSet<_> = self
            .remote
            .items
            .iter()
            .map(|item| name(item).to_ascii_lowercase())
            .collect();
        let mut suggestion = "New folder".to_owned();
        let mut number = 2;
        while taken.contains(&suggestion.to_ascii_lowercase()) {
            suggestion = format!("New folder ({number})");
            number += 1;
        }
        self.single(Dialog::Mkdir, "name", "New folder", &suggestion);
        self.fields[0].field.field_mut().select_all();
    }

    pub(super) fn start_rename(&mut self, item: &Value) {
        self.single(Dialog::Rename, "newName", "Rename to", name(item));
        let field = self.fields[0].field.field_mut();
        field.select_all();
        if !folder(item)
            && let Some((base, ext)) = name(item).rsplit_once('.')
            && !base.is_empty()
        {
            for _ in 0..=ext.chars().count() {
                field.key(mdshared_ui::textfield::EditKey::Left, false, true);
            }
        }
    }

    fn reviewed_types_match(&self, items: &[Value]) -> bool {
        // Check the frozen selection, not the possibly changed grid focus.
        let mut reviewed = std::collections::HashMap::with_capacity(items.len());
        for item in items {
            let Some(is_folder) = item["isFolder"].as_bool() else {
                return false;
            };
            if !leaf(name(item)) || reviewed.insert(name(item), Some(is_folder)).is_some() {
                return false;
            }
        }
        for entry in &self.remote.items {
            // Keep matched names in the map: a second row with the same name
            // makes the reviewed target ambiguous, even if its type matches.
            if let Some(expected) = reviewed.get_mut(name(entry))
                && expected.take().is_none_or(|kind| entry["isFolder"] != kind)
            {
                return false;
            }
        }
        reviewed.values().all(Option::is_none)
    }

    pub(super) fn review_supported(&self, site: &Value) -> bool {
        has(&self.hello, "sitesReviewGuard") && !text(site, "id").is_empty() && valid_revision(site)
    }

    pub(super) fn review_current(&self, kind: &str, req: &Value) -> bool {
        let matches = |site: &Value| {
            self.review_supported(site)
                && req["id"] == site["id"]
                && req["expectedRevision"] == site["revision"]
        };
        match kind {
            "sites.remove" => matches(&self.site) && self.site["unsaved"] != true,
            "sites.close" if self.dialog == Dialog::Address => self
                .sites
                .iter()
                .any(|site| site["unsaved"] == true && matches(site)),
            "sites.close" => matches(&self.site) && self.site["unsaved"] == true,
            "sites.trust" if req["forgetCertificates"] == true => {
                matches(&self.site) && self.can_forget_certificate()
            }
            "sites.trust" | "sites.trustSftpEndpoint" => matches(&self.site),
            "sites.preview" => self.preview_request_current(req),
            "sites.count" | "sites.delete" | "sites.deleteFiles" => {
                let items = rows(req, "items");
                let recursive = items.iter().any(folder);
                matches(&self.site)
                    && self.remote.ready
                    && req["path"] == self.remote.path
                    && !self.remote.listing.trim().is_empty()
                    && req["listing"] == self.remote.listing
                    && !items.is_empty()
                    && (recursive || has(&self.hello, "sitesDeleteFiles"))
                    && (kind == "sites.count" || recursive == (kind == "sites.delete"))
                    && self.reviewed_types_match(items)
            }
            _ => true,
        }
    }

    pub(super) fn pending_count(&self) -> Option<&Value> {
        let (kind, request) = self.pending.as_ref()?;
        (kind == "sites.count").then_some(request)
    }

    // A reopened review can have an identical selection and listing. Only the
    // desktop's wire request ID distinguishes its reply from a cancelled read.
    pub(crate) fn track_count(&mut self, id: &str) {
        if self.pending_count().is_some() {
            self.count_id = Some(id.to_owned());
        }
    }

    pub(crate) fn current_count(&self, id: &str) -> bool {
        self.count_id.as_deref() == Some(id) && self.pending_count().is_some()
    }

    pub(super) fn mutation_problem(&self) -> Option<&'static str> {
        match self.dialog {
            Dialog::Mkdir => name_problem(self.value("name")),
            Dialog::Rename => name_problem(self.value("newName")),
            _ => None,
        }
    }

    pub(super) fn mutation_action(&mut self, id: &str) -> bool {
        if self.dialog == Dialog::Confirm {
            let Some(c) = &mut self.confirm else {
                return false;
            };
            if c.cmd.0 != "sites.delete" {
                return false;
            }
            // Consent belongs to this frozen count, never the current selection.
            if id == "contents" {
                if self.page == self.last_page {
                    c.contents_checked = !c.contents_checked;
                }
                return true;
            }
            return id == "confirm" && !c.contents_checked;
        }
        if id != "submit" || !matches!(self.dialog, Dialog::Mkdir | Dialog::Rename) {
            return false;
        }
        if let Some(problem) = self.mutation_problem() {
            self.notice = problem.into();
            return true;
        }
        if self.dialog == Dialog::Mkdir && has(&self.site, "newFolder") {
            let body = json!({"id":self.id(),"path":self.remote.path,"name":self.value("name")});
            self.reset_dialog();
            self.push("sites.mkdir", body);
        } else if self.dialog == Dialog::Rename && self.target["id"] == self.id() {
            let value = self.value("newName").to_owned();
            if value == name(&self.target) {
                self.reset_dialog();
                return true;
            }
            let mut body = self.target.take();
            body["newName"] = json!(value);
            self.ask(
                "Rename on the remote?",
                vec![
                    endpoint(&self.site),
                    join(text(&body, "path"), name(&body)),
                    format!("To: {value}"),
                ],
                "Rename",
                "sites.rename",
                body,
            );
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selected_file() -> Sites {
        let mut s = Sites {
            visible: true,
            hello: json!({"capabilities":["sites","sitesDeleteFiles","sitesReviewGuard"]}),
            site: json!({"id":"nas","revision":"11111111111111111111111111111111","name":"NAS","host":"nas.example","kind":"sftp"}),
            ..Sites::default()
        };
        s.remote.ready = true;
        s.remote.path = "/docs".into();
        s.remote.listing = "revision".into();
        s.remote
            .items
            .push(json!({"name":"report","isFolder":false}));
        s.remote.picked.insert(0);
        s
    }

    fn hits(s: &mut Sites) -> Vec<String> {
        let mut gfx = mdshared_ui::gfx::Gfx::new();
        let mut bitmap = mdshared_text::Bitmap::new(1280, 720);
        let mut hits = Vec::new();
        s.draw(
            &mut Painter::new(&mut bitmap, &mut gfx, 1.),
            Rect::new(0., 0., 1280., 720.),
            true,
            &mut |_, id| hits.push(id.to_owned()),
        );
        hits
    }

    fn click(s: &mut Sites, id: &str) -> Option<Command> {
        let rendered = hits(s);
        assert!(
            rendered.iter().any(|hit| hit == id),
            "{id} missing: {rendered:?}"
        );
        s.action(id)
    }

    #[test]
    fn mkdir_selects_first_free_suggestion_across_files_and_folders() {
        for (names, expected) in [
            (vec![], "New folder"),
            (vec!["NEW FOLDER"], "New folder (2)"),
            (
                vec!["new Folder", "NEW FOLDER (2)", "New folder (4)"],
                "New folder (3)",
            ),
        ] {
            let mut s = selected_file();
            s.site["capabilities"] = json!(["newFolder"]);
            for (i, name) in names.iter().enumerate() {
                s.remote.items.push(json!({"name":name,"isFolder":i == 1}));
            }
            assert!(click(&mut s, "sites.mkdir").is_none());
            assert_eq!(s.value("name"), expected);
            assert_eq!(
                s.fields[s.focus].field.field_mut().selected_text(),
                expected
            );
            let (_, body) = click(&mut s, "sites.submit").unwrap();
            assert_eq!(body["name"], expected);
        }
    }

    #[test]
    fn typing_in_rename_preserves_only_the_last_file_extension() {
        for (name, folder, expected) in [
            ("資料.tar.文書", false, "new.文書"),
            (".env", false, "new"),
            (".env.local", false, "new.local"),
            ("report.", false, "new."),
            ("docs.2026", true, "new"),
            ("README", false, "new"),
        ] {
            let mut s = selected_file();
            s.remote.items[0] = json!({"name":name,"isFolder":folder});
            assert!(click(&mut s, "sites.rename").is_none());
            hits(&mut s);
            s.fields[s.focus].field.field_mut().insert("new");
            assert_eq!(s.value("newName"), expected, "{name}");
        }
    }

    #[test]
    fn rendered_name_editors_validate_and_preserve_literal_names() {
        for (action, key) in [("sites.rename", "newName"), ("sites.mkdir", "name")] {
            let mut s = selected_file();
            assert!(!hits(&mut s).iter().any(|id| id == "sites.mkdir"));
            s.site["capabilities"] = json!(["newFolder"]);
            assert!(click(&mut s, action).is_none());
            if key == "newName" {
                assert_eq!(s.value(key), "report");
                assert!(click(&mut s, "sites.submit").is_none());
                assert!(!s.modal() && s.next_command().is_none());
                assert!(click(&mut s, action).is_none());
            }
            for invalid in ["", "a/b", ".."] {
                s.set_field(key, invalid);
                assert!(!hits(&mut s).iter().any(|id| id == "sites.submit"));
            }
            let literal = r" Q4\final ";
            s.set_field(key, literal);
            let cmd = click(&mut s, "sites.submit");
            if key == "name" {
                assert_eq!(
                    cmd,
                    Some((
                        "sites.mkdir".into(),
                        json!({"id":"nas","path":"/docs","name":literal})
                    ))
                );
            } else {
                assert!(cmd.is_none() && s.next_command().is_none());
                assert!(click(&mut s, "sites.cancel").is_none());
                assert!(s.next_command().is_none());
                assert!(click(&mut s, action).is_none());
                s.set_field(key, literal);
                assert!(click(&mut s, "sites.submit").is_none());
                assert_eq!(
                    click(&mut s, "sites.confirm"),
                    Some((
                        "sites.rename".into(),
                        json!({"id":"nas","path":"/docs","name":"report","newName":literal})
                    ))
                );
            }
        }
    }

    #[test]
    fn rendered_count_review_requires_folder_consent_and_reuses_the_counted_request() {
        for recursive in [false, true] {
            let mut s = selected_file();
            if recursive {
                s.remote
                    .items
                    .push(json!({"name":"photos","isFolder":true}));
                s.remote.picked.insert(1);
                assert!(!hits(&mut s).iter().any(|id| id == "sites.rename"));
            }
            let (kind, request) = click(&mut s, "sites.delete").unwrap();
            assert_eq!(kind, "sites.count");
            assert_eq!(request["listing"], "revision");
            assert_eq!(request["expectedRevision"], s.site["revision"]);
            assert_eq!(
                request["items"].as_array().unwrap().len(),
                if recursive { 2 } else { 1 }
            );
            s.reply(
                "sites.countResult",
                &json!({
                    "ok":true,"files":if recursive { 8 } else { 1 },"folders":u8::from(recursive),
                    "bytes":2048,"sizeUnknown":true,"missing":0
                }),
            );
            let review = hits(&mut s);
            assert!(s.confirm.as_ref().unwrap().lines[1].contains("at least"));
            assert_eq!(review.iter().any(|id| id == "sites.contents"), recursive);
            if recursive {
                assert!(!review.iter().any(|id| id == "sites.confirm"));
                assert!(click(&mut s, "sites.contents").is_none());
            }
            let expected = if recursive {
                "sites.delete"
            } else {
                "sites.deleteFiles"
            };
            assert_eq!(
                click(&mut s, "sites.confirm"),
                Some((expected.into(), request))
            );
        }
    }

    #[test]
    fn rendered_delete_rejects_a_second_listing_entry_with_the_reviewed_name() {
        let mut s = selected_file();
        assert_eq!(click(&mut s, "sites.delete").unwrap().0, "sites.count");
        s.reply(
            "sites.countResult",
            &json!({"ok":true,"files":1,"folders":0,"bytes":12,"missing":0}),
        );
        s.remote
            .items
            .push(json!({"name":"report","isFolder":true}));
        assert!(click(&mut s, "sites.confirm").is_none());
        assert!(!s.modal() && s.next_command().is_none());
    }

    #[test]
    fn counting_only_exposes_cancel_and_reopening_requires_a_new_reply_id() {
        use mdshared_text::Bitmap;
        use mdshared_ui::gfx::Gfx;

        let mut s = selected_file();
        let first = s.action("sites.delete").unwrap();
        assert_eq!(first.0, "sites.count");
        s.track_count("first");
        assert!(s.modal() && s.confirm.is_none() && s.current_count("first"));
        let mut gfx = Gfx::new();
        let mut bitmap = Bitmap::new(900, 600);
        let mut p = Painter::new(&mut bitmap, &mut gfx, 1.0);
        let mut hits = Vec::new();
        s.draw(&mut p, Rect::new(0., 0., 900., 600.), true, &mut |_, id| {
            hits.push(id.to_owned())
        });
        assert_eq!(hits, ["sites.cancel", "sites.cancel"]); // title × and footer
        assert!(s.action("sites.confirm").is_none());
        assert!(s.action(&hits[1]).is_none());
        assert!(!s.modal() && s.pending.is_none() && !s.current_count("first"));

        assert_eq!(s.action("sites.delete").unwrap(), first);
        s.track_count("second");
        assert!(!s.current_count("first"));
        assert!(s.current_count("second"));
        s.reply(
            "sites.countResult",
            &json!({"ok":true,"files":1,"folders":0,"missing":0,"bytes":12}),
        );
        assert!(!s.current_count("second"));
        assert!(s.action("sites.confirm").is_none()); // fresh review not drawn yet
        assert_eq!(s.confirm.as_ref().unwrap().cmd.0, "sites.deleteFiles");
    }

    #[test]
    fn failed_or_unexpected_count_never_offers_a_delete_fallback() {
        let mut s = selected_file();
        for kind in ["error", "sites.browseResult", "sites.countResult"] {
            s.action("sites.delete").unwrap();
            s.track_count("request");
            let ok = kind != "sites.countResult";
            s.reply(
                kind,
                &json!({"ok":ok,"files":1,"folders":0,"missing":0,"bytes":12}),
            );
            assert!(!s.modal() && !s.current_count("request"));
            assert!(s.action("sites.confirm").is_none());
            assert!(s.pending.is_none() && s.queue.is_empty());
        }
    }

    #[test]
    fn host_name_fixtures_and_utf16_boundary() {
        for valid in ["new folder", ".hidden", r"a\b", "Ünîcode 雪", "...", " . "] {
            assert_eq!(name_problem(valid), None, "{valid:?}");
        }
        for (input, expected) in [
            ("", "Type a name."),
            (" \t\u{2003}", "Type a name."),
            (".", "That name can't be used."),
            ("..", "That name can't be used."),
            ("a/b", "A name can't hold a slash (/)."),
            ("a\tb", "That name holds a character that can't be used."),
            (
                "line\nbreak",
                "That name holds a character that can't be used.",
            ),
            ("a\u{80}", "That name holds a character that can't be used."),
        ] {
            assert_eq!(name_problem(input), Some(expected), "{input:?}");
        }
        assert_eq!(name_problem(&"x".repeat(255)), None);
        assert_eq!(name_problem(&format!("{}x", "😀".repeat(127))), None);
        for long in ["x".repeat(256), "😀".repeat(128)] {
            assert_eq!(
                name_problem(&long),
                Some("That name is too long (255 characters at most).")
            );
        }
    }

    #[test]
    fn both_editors_block_invalid_submit_and_preserve_literal_names() {
        let mut s = Sites {
            site: json!({"id":"nas","capabilities":["newFolder"]}),
            ..Sites::default()
        };
        for value in ["a/b", r" a\b "] {
            s.single(Dialog::Mkdir, "name", "New folder", value);
            s.dialog_action("submit");
            if value == "a/b" {
                assert_eq!(s.mutation_problem(), Some("A name can't hold a slash (/)."));
                assert!(s.queue.is_empty());
            } else {
                assert_eq!(s.queue.pop_front().unwrap().1["name"], value);
            }
            s.single(Dialog::Rename, "newName", "Rename to", value);
            s.target = json!({"id":"nas","path":"/","name":"old"});
            s.dialog_action("submit");
            if value == "a/b" {
                assert!(s.confirm.is_none());
                assert!(s.queue.is_empty());
            } else {
                assert_eq!(s.confirm.as_ref().unwrap().cmd.1["newName"], value);
            }
        }
    }

    #[test]
    fn recursive_delete_requires_fresh_explicit_consent_on_last_page() {
        let mut s = Sites::default();
        let request = json!({"items":[{"name":"docs","isFolder":true}],"listing":"rev"});
        for cancel in [true, false] {
            s.ask("Delete?", vec![], "Delete", "sites.delete", request.clone());
            s.dialog_action("contents");
            s.last_page = 0;
            s.dialog_action("confirm");
            assert!(s.queue.is_empty() && s.confirm.is_some());
            s.dialog_action("contents");
            if cancel {
                s.cancel_dialog();
            } else {
                s.dialog_action("contents");
                s.dialog_action("confirm");
                assert!(s.queue.is_empty());
                s.dialog_action("contents");
                s.dialog_action("confirm");
                assert_eq!(
                    s.queue.pop_front(),
                    Some(("sites.delete".into(), request.clone()))
                );
            }
        }
    }
}
