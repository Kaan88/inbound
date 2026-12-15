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
