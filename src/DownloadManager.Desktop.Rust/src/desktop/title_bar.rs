use mdshared_ui::gfx::{Face, Painter, Rect};

// AppKit overlays its controls on the full-size content view.
const LEADING: f32 = if cfg!(target_os = "macos") { 88. } else { 12. };
const SIDE: f32 = 20.;
// assets/inbound-icon.png (the AppIcon source), Lanczos resized to 40×40 RGBA.
const ICON: &[u8; 40 * 40 * 4] = include_bytes!("../../resources/title-icon.rgba");

pub(crate) fn app_icon(p: &mut Painter<'_>, area: Rect) {
    const LARGE: &[u8; 128 * 128 * 4] = include_bytes!("../../resources/about-icon.rgba");
    p.image(LARGE, 128, 128, area, 0., 1.);
}

pub(crate) fn draw(p: &mut Painter<'_>, bar: Rect, title: &str, ink: [u8; 3]) {
    draw_at(p, bar, title, ink, LEADING);
}

fn draw_at(p: &mut Painter<'_>, bar: Rect, title: &str, ink: [u8; 3], leading: f32) {
    let icon = Rect::new(bar.x + leading, bar.cy() - SIDE / 2., SIDE, SIDE);
    if icon.right() > bar.right() {
        return;
    }
    p.image(ICON, 40, 40, icon, 0., 1.);
    let x = icon.right() + 6.;
    let width = bar.right() - x - 12.;
    if width > 0. {
        p.text(Face::Ui, 12., x, bar.cy(), title, ink, width);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mdshared_text::Bitmap;
    use mdshared_ui::gfx::Gfx;

    #[test]
    fn mac_title_keeps_native_controls_clear_and_draws_icon_before_text() {
        for scale in [1, 2] {
            let mut bitmap = Bitmap::new(700 * scale, 40 * scale);
            let bar = Rect::new(0., 0., 700., 40.);
            let mut gfx = Gfx::new();
            let mut p = Painter::new(&mut bitmap, &mut gfx, scale as f32);
            p.fill(bar, [255; 3]);
            draw_at(&mut p, bar, "Inbound Download Manager", [0; 3], 88.);
            let marked = |a: usize, b: usize| {
                let s = scale as usize * 4;
                bitmap.pixels.chunks_exact(700 * s).any(|row| {
                    row[a * s..b * s]
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .any(|px| px[..3] != [255; 3])
                })
            };
            assert!(!marked(0, 88));
            assert!(marked(88, 108));
            assert!(!marked(108, 113));
            assert!(marked(114, 400));
        }
    }
}
