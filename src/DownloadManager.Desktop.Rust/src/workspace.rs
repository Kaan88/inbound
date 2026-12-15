//! Main-window connection banners and body states from mockup-alt-b.
use mdshared_ui::gfx::{
    Face::{Semibold, Ui},
    Painter, Rect, Rgb, mix, rgb,
};
use std::{sync::OnceLock, time::Instant};

struct Colors {
    page: Rgb,
    card: Rgb,
    line: Rgb,
    ink: Rgb,
    muted: Rgb,
    accent: Rgb,
    on_accent: Rgb,
}

impl Colors {
    fn new(dark: bool) -> Self {
        let pair = |d, l| rgb(if dark { d } else { l });
        Self {
            page: pair(0x181818, 0xffffff),
            card: pair(0x292929, 0xffffff),
            line: pair(0x383838, 0xdcdcdc),
            ink: pair(0xe6e6e6, 0x1b1b1b),
            muted: pair(0xa3a3a3, 0x5c5c5c),
            accent: pair(0x4aa3f0, 0x1f6fc5),
            on_accent: pair(0x0b1a24, 0xffffff),
        }
    }
}

fn banner_buttons(bounds: Rect, state: &str) -> (Option<Rect>, Option<Rect>, Rect) {
    let y = bounds.cy() - 13.5;
    let right = bounds.right() - 12.;
    let available = (bounds.w - 24.).max(0.);
    let error = state != "disconnected";
    let scale = (available
        / match state {
            "error" => 271.40625,
            "rejected" => 210.71875,
            _ => 50.6875,
        })
    .min(1.);
    let width = scale * if error { 111.359375 } else { 50.6875 };
    let primary = Rect::new(right - width, y, width, 26.);
    let edit = error.then(|| Rect::new(primary.x - 99.359375 * scale, y, 89.359375 * scale, 26.));
    let retry = edit
        .filter(|_| state == "error")
        .map(|r| Rect::new(r.x - 60.6875 * scale, y, 50.6875 * scale, 26.));
    (retry, edit, primary)
}

/// Paint just the full-width 43 DIP infobar. The cached list and inspector stay
/// below it. `message` is a display-ready lead; an empty lead uses the default.
/// Use `error` for a transient remote outage, `rejected` for rejected credentials,
/// and `disconnected` for a local pipe failure.
pub fn banner(
    p: &mut Painter<'_>,
    bounds: Rect,
    state: &str,
    message: &str,
    dark: bool,
    hit: &mut dyn FnMut(Rect, &str),
) {
    if !matches!(state, "disconnected" | "error" | "rejected") || bounds.w <= 24. || bounds.h < 27.
    {
        return;
    }
    let c = Colors::new(dark);
    let error = state != "disconnected";
    let rejected = state == "rejected";
    let (bg, lead, detail, label, action) = if error {
        (
            if dark { 0x34201e } else { 0xfdf1f0 },
            if rejected {
                "Pairing rejected."
            } else {
                "Server is unreachable."
            },
            " Showing the last known list; speeds and times are hidden.",
            "Back to This PC",
            "local",
        )
    } else {
        (
            if dark { 0x3a3020 } else { 0xfff4ce },
            "Not connected: the Host pipe closed.",
            " Reconnecting automatically…",
            "Retry",
            "retry",
        )
    };
    let clip = p.clip(bounds);
    p.fill(bounds, rgb(bg));
    p.fill(
        Rect::new(bounds.x, bounds.bottom() - 1., bounds.w, 1.),
        c.line,
    );
    let (retry, edit, primary) = banner_buttons(bounds, state);
    let x = bounds.x + 12.;
    let room = retry.or(edit).unwrap_or(primary).x - 10. - x;
    if room > 0. {
        let detail = if rejected && !message.trim().is_empty() {
            " rejected this PC’s pairing. Pair again to reconnect."
        } else if error && !message.trim().is_empty() {
            " is unreachable. Showing the last known list; speeds and times are hidden."
        } else {
            detail
        };
        let lead = if message.trim().is_empty() {
            lead
        } else {
            message.trim()
        };
        // The mockup uses bold for the pipe-closed lead; the toolkit's
        // heaviest face is semibold. Match its advance at both DPI scales.
        let size = if error { 12.5 } else { 12.9 };
        let w = p.measure(Semibold, size, lead);
        p.text(Semibold, size, x, primary.cy(), lead, c.ink, room);
        if w < room {
            p.text(Ui, 12.5, x + w, primary.cy(), detail, c.ink, room - w);
        }
    }
    if let Some(retry) = retry {
        p.frame(retry, 6., c.card, c.line);
        p.text_center(Ui, 12., retry, "Retry", c.ink);
        hit(retry, "retry");
    }
    if let Some(edit) = edit {
        p.frame(edit, 6., c.card, c.line);
        let (label, action) = if rejected {
            ("Pair Again…", "pair-again")
        } else {
            ("Edit server…", "edit-server")
        };
        p.text_center(Ui, 12., edit, label, c.ink);
        hit(edit, action);
    }
    p.rbox(primary, 6., c.accent);
    p.text_center(Semibold, 12., primary, label, c.on_accent);
    hit(primary, action);
    p.restore(clip);
}

const HELP: &str =
    "Drop a .torrent file here, paste a URL or magnet link with Ctrl+V, or add one below.";

fn card_layout(body: Rect, lines: usize) -> (Rect, Rect) {
    let width = (body.w - 60.).max(body.w.min(216.)).min(440.);
    let height = 141. + lines as f32 * 16.;
    let card = Rect::new(
        body.cx() - width / 2.,
        body.cy() - height / 2.,
        width,
        height,
    );
    let w = (width - 24.).clamp(0., 191.640625);
    let button = Rect::new(body.cx() - w / 2., card.bottom() - 42., w, 30.);
    (card, button)
}

fn empty(p: &mut Painter<'_>, body: Rect, c: &Colors, hit: &mut dyn FnMut(Rect, &str)) {
    let width = card_layout(body, 0).0.w - 24.;
    if width <= 0. {
        return;
    }
    let lines = p.paragraph_lines(Ui, 12., width, HELP, c.muted);
    let (card, mut button) = card_layout(body, lines.len());
    if card.h <= body.h {
        p.frame(card, 8., c.card, c.line);
        let row = |y, h| Rect::new(card.x + 12., card.y + y, width, h);
        p.text_center(Ui, 30., row(12., 40.), "⬇", mix(c.card, c.ink, 0.55));
        p.text_center(Semibold, 13., row(62., 17.), "No downloads yet", c.ink);
        for (i, line) in lines.iter().enumerate() {
            p.text_center(
                Ui,
                12.,
                row(89. + 16. * i as f32, 16.),
                HELP[line.range.clone()].trim(),
                c.muted,
            );
        }
    } else {
        button.h = body.h.min(30.);
        button.y = body.cy() - button.h / 2.;
    }
    p.rbox(button, 6., c.accent);
    p.text_center(
        Semibold,
        12.5,
        button,
        "+ Add URL, Links or Torrent",
        c.on_accent,
    );
    hit(button, "add");
}

/// Body after the filter strip. Repaint while loading for the one-second spin.
pub fn draw(
    p: &mut Painter<'_>,
    bounds: Rect,
    state: &str,
    dark: bool,
    hit: &mut dyn FnMut(Rect, &str),
) {
    if bounds.w <= 0.
        || bounds.h <= 0.
        || !matches!(state, "empty" | "loading" | "no-matches" | "no-waiting")
    {
        return;
    }
    let c = Colors::new(dark);
    let clip = p.clip(bounds);
    p.fill(bounds, c.page);
    match state {
        "empty" => empty(p, bounds, &c, hit),
        "loading" => {
            static START: OnceLock<Instant> = OnceLock::new();
            let phase = START.get_or_init(Instant::now).elapsed().subsec_nanos() as f32 / 1e9;
            let y = bounds.cy() - 14.5;
            p.arc(bounds.cx(), y, 12.5, 3., 0., 1., c.line, 1.);
            p.arc(
                bounds.cx(),
                y,
                12.5,
                3.,
                phase - 0.125,
                phase + 0.125,
                c.accent,
                1.,
            );
            let label = Rect::new(bounds.x, bounds.cy() + 11.5, bounds.w, 17.);
            p.text_center(Ui, 13., label, "Connecting…", c.muted);
        }
        _ => {
            let label = if state == "no-waiting" {
                "Nothing is waiting for TorBox."
            } else {
                "No downloads here."
            };
            p.text_center(Ui, 13., bounds, label, c.muted);
        }
    }
    p.restore(clip);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_card_centers_in_post_filter_body() {
        let (card, add) = card_layout(Rect::new(196., 82., 1404., 890.), 2);
        assert_eq!((card.x, card.y, card.w, card.h), (678., 440.5, 440., 173.));
        // Browser layout rounds the centered button to a 1/64 CSS pixel.
        assert!((add.x - 802.171875).abs() < 1. / 64.);
        assert_eq!((add.y, add.w, add.h), (571.5, 191.640625, 30.));
    }

    #[test]
    fn connection_actions_follow_full_width_infobar() {
        let bar = Rect::new(0., 46., 1600., 43.);
        let (retry, edit, local) = banner_buttons(bar, "error");
        assert!(retry.unwrap().right() < edit.unwrap().x);
        assert!(banner_buttons(bar, "rejected").0.is_none());
        assert_eq!(
            (edit.unwrap().x, local.x, local.y),
            (1377.28125, 1476.640625, 54.)
        );
        let (_, edit, retry) = banner_buttons(bar, "disconnected");
        assert!(edit.is_none());
        assert_eq!((retry.x, retry.right()), (1537.3125, 1588.));
    }

    #[test]
    fn compact_actions_do_not_overlap_or_escape_their_pane() {
        let bar = Rect::new(196., 46., 180., 43.);
        let (retry, edit, local) = banner_buttons(bar, "error");
        let edit = edit.unwrap();
        let retry = retry.unwrap();
        assert!(retry.x >= bar.x && retry.right() < edit.x);
        assert!(edit.x >= bar.x && edit.right() < local.x && local.right() <= bar.right());
        let body = Rect::new(196., 125., 180., 400.);
        let (card, add) = card_layout(body, 4);
        assert!(card.x >= body.x && card.right() <= body.right());
        assert!(add.x >= card.x + 12. && add.right() <= card.right() - 12.);
    }
}
