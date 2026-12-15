use super::*;

enum Block {
    Text(String, Rgb),
    Property(&'static str, String, bool),
    Key(usize, Vec<String>),
    Gap,
}

impl Block {
    fn height(&self) -> f32 {
        match self {
            Self::Text(..) => 17.,
            Self::Property(_, _, mono) => {
                if *mono {
                    15.
                } else {
                    21.
                }
            }
            Self::Key(_, lines) => 43. + 22. * lines.len() as f32,
            Self::Gap => 12.,
        }
    }
}

impl Ui<'_, '_> {
    pub(super) fn trust_review(&mut self, s: &mut Sites, b: Rect, c: &mut Confirmation) {
        let pal = self.pal;
        let review = c.trust.as_mut().unwrap();
        review.visible.clear();
        review.drawn = None;
        let tls = c.cmd.0 == "sites.trust";
        let w = b.w.min(if tls { 600. } else { 580. });
        if review.layout.replace((w, b.h)) != Some((w, b.h)) {
            // Reflow can move an unseen key or warning onto an earlier page.
            s.page = 0;
        }
        let width = w - 38.;
        let mut blocks = vec![];
        let endpoint = &c.lines[0];
        let intro = if tls {
            vec![
                format!("{endpoint} showed a certificate the system doesn’t trust."),
                "Trust it only if it belongs to your server. Inbound will connect only".into(),
                "when the server shows a certificate it trusts.".into(),
            ]
        } else {
            vec![
                format!("{endpoint} identified itself with the keys below."),
                if c.cmd.0 == "draft" {
                    "Test only uses the selected keys. It doesn’t save them.".into()
                } else {
                    "Inbound will connect only if the server shows a selected key again.".into()
                },
            ]
        };
        for line in self.wrap(&intro, Face::Ui, width - 3.) {
            blocks.push(Block::Text(line, pal.text));
        }
        if tls {
            blocks.push(Block::Gap);
            for (label, value) in ["Issued to", "Issued by", "Valid", "SHA-256 fingerprint"]
                .into_iter()
                .zip(&c.lines[1..])
            {
                let mono = label == "SHA-256 fingerprint";
                let face = if mono { Face::Mono } else { Face::Ui };
                let lines = self.wrap(std::slice::from_ref(value), face, width - 124.);
                for (i, line) in lines.into_iter().enumerate() {
                    blocks.push(Block::Property(if i == 0 { label } else { "" }, line, mono));
                }
            }
        } else {
            for line in self.wrap(&c.lines[1..], Face::Ui, width - 3.) {
                blocks.push(Block::Text(line, pal.warn));
            }
            for (index, key) in review.keys.iter().enumerate() {
                blocks.push(Block::Gap);
                let parts = self.wrap(
                    std::slice::from_ref(&key.fingerprint),
                    Face::Mono,
                    width - 48.,
                );
                blocks.push(Block::Key(index, parts));
            }
        }
        blocks.push(Block::Gap);
        let instructions = if tls {
            [
                "Compare the SHA-256 fingerprint with the certificate on your server.",
                "Ask your administrator over a separate channel if you’re unsure.",
            ]
        } else {
            [
                "Compare each selected fingerprint with the one your administrator gave you,",
                "or with ssh-keygen -lf on the server’s host key file.",
            ]
        };
        for line in instructions {
            for part in self.wrap(&[line.into()], Face::Ui, width - 3.) {
                blocks.push(Block::Text(part, pal.muted));
            }
        }
        if tls {
            blocks.push(Block::Gap);
            let warning = if s.site["kind"] == "ftp" {
                [
                    "FTPS remotes share a trust store. Trusting this certificate can affect",
                    "other FTPS remotes. Trust only a certificate from your own server.",
                ]
            } else {
                [
                    "This certificate will be trusted for this remote. Only trust a certificate",
                    "from your own server, even if its name and dates look right.",
                ]
            };
            for line in warning {
                for part in self.wrap(&[line.into()], Face::Ui, width - 3.) {
                    blocks.push(Block::Text(part, pal.muted));
                }
            }
        }
        // Page whole cards, including their checkboxes. Never enable a decision
        // when even one fingerprint cannot fit in the available viewport.
        let capacity = b.h - 144.;
        if width < 245. || capacity < 35. || blocks.iter().any(|item| item.height() > capacity) {
            let panel = self.review_panel(b, w, b.h.min(220.), &c.title);
            self.label(
                panel.inset(18.),
                "Enlarge the window to verify the server.",
                pal.warn,
            );
            self.review_footer(s, panel, "disabled", &c.label);
            return;
        }
        let mut pages = vec![0];
        let mut used = 0.;
        for (i, item) in blocks.iter().enumerate() {
            if used + item.height() > capacity {
                pages.push(i);
                used = 0.;
            }
            used += item.height();
        }
        s.last_page = pages.len() - 1;
        s.page = s.page.min(s.last_page);
        let h = if s.last_page > 0 { b.h } else { 144. + used };
        let title = if let Some(host) = &self.host {
            format!("{}  ·  {host}", c.title)
        } else {
            c.title.clone()
        };
        let panel = self.review_panel(b, w, h, &title);
        let x = panel.x + 19.;
        let mut y = panel.y + 72.;
        let end = pages.get(s.page + 1).copied().unwrap_or(blocks.len());
        for block in &blocks[pages[s.page]..end] {
            match block {
                Block::Text(line, ink) => {
                    self.p.text(Face::Ui, 12., x, y + 8.5, line, *ink, width);
                }
                Block::Property(label, value, mono) => {
                    self.p
                        .text(Face::Ui, 11.5, x, y + 8., label, pal.muted, 116.);
                    self.p.text(
                        if *mono { Face::Mono } else { Face::Ui },
                        12.,
                        x + 120.,
                        y + 8.,
                        value,
                        pal.text,
                        width - 120.,
                    );
                }
                Block::Key(i, parts) => {
                    let key = &review.keys[*i];
                    let card = r(x, y, width, block.height());
                    self.p.frame(card, 7., pal.pane, pal.line);
                    let bits = match key.algorithm.as_str() {
                        "ssh-ed25519" | "ecdsa-sha2-nistp256" => " 256",
                        "ecdsa-sha2-nistp384" => " 384",
                        "ecdsa-sha2-nistp521" => " 521",
                        _ => "",
                    };
                    self.p.text(
                        Face::Mono,
                        12.,
                        x + 12.,
                        y + 21.,
                        &format!("{}{bits}", key.algorithm),
                        pal.text,
                        width - 48.,
                    );
                    for (j, part) in parts.iter().enumerate() {
                        self.p.text(
                            Face::Mono,
                            12.,
                            x + 12.,
                            y + 42. + 22. * j as f32,
                            part,
                            pal.text,
                            width - 48.,
                        );
                    }
                    let id = format!("trustKey:{i}");
                    self.choice(
                        r(card.right() - 30., y + 10., 29., 22.),
                        "",
                        "",
                        key.selected,
                        false,
                    );
                    self.hit(card, &id);
                    review.visible.push(*i);
                }
                Block::Gap => {}
            }
            y += block.height();
        }
        review.drawn = Some(s.page);
        self.review_footer(
            s,
            panel,
            if review.allowed() {
                "confirm"
            } else {
                "disabled"
            },
            &c.label,
        );
    }
}
