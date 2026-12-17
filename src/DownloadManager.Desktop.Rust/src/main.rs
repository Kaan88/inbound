#![cfg_attr(windows, windows_subsystem = "windows")]
use inbound_desktop::desktop::Desktop;
use mdshared_ui::{host, platform};

#[cfg(windows)]
mod window_icon {
    use inbound_desktop::desktop::Desktop;
    use mdshared_ui::host;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON,
    };
    use winit::{
        dpi::PhysicalSize,
        platform::windows::{IconExtWindows, WindowExtWindows},
        window::{Icon, Window},
    };

    const APP_ICON_RESOURCE_ID: u16 = 1;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetSystemMetricsForDpi(nindex: i32, dpi: u32) -> i32;
    }

    fn metric(index: i32, dpi: u32) -> Option<u32> {
        // SAFETY: `GetSystemMetricsForDpi` and `GetSystemMetrics` take integer metric IDs only.
        let value = unsafe {
            let scaled = GetSystemMetricsForDpi(index, dpi);
            if scaled > 0 {
                scaled
            } else {
                GetSystemMetrics(index)
            }
        };
        u32::try_from(value).ok().filter(|&v| v > 0)
    }

    fn load_icon(cx_metric: i32, cy_metric: i32, dpi: u32) -> Option<Icon> {
        let size = metric(cx_metric, dpi)
            .zip(metric(cy_metric, dpi))
            .map(|(w, h)| PhysicalSize::new(w, h));
        Icon::from_resource(APP_ICON_RESOURCE_ID, size)
            .or_else(|_| Icon::from_resource(APP_ICON_RESOURCE_ID, None))
            .ok()
    }

    fn apply(window: &Window, scale_factor: f64) {
        let dpi = (scale_factor * 96.0).round().clamp(48.0, 768.0) as u32;
        if let Some(small) = load_icon(SM_CXSMICON, SM_CYSMICON, dpi) {
            window.set_window_icon(Some(small));
        }
        if let Some(big) = load_icon(SM_CXICON, SM_CYICON, dpi) {
            window.set_taskbar_icon(Some(big));
        }
    }

    pub struct App(pub Desktop);

    impl host::App for App {
        type Message = <Desktop as host::App>::Message;

        fn start(&mut self, cx: &mut host::Cx<'_, Self::Message>) {
            apply(cx.window(), cx.window().scale_factor());
            <Desktop as host::App>::start(&mut self.0, cx);
        }

        fn event(&mut self, cx: &mut host::Cx<'_, Self::Message>, event: host::Event) {
            <Desktop as host::App>::event(&mut self.0, cx, event);
        }

        fn draw(
            &mut self,
            cx: &mut host::Cx<'_, Self::Message>,
            p: &mut mdshared_ui::gfx::Painter,
            damage: mdshared_ui::gfx::Rect,
        ) {
            <Desktop as host::App>::draw(&mut self.0, cx, p, damage);
        }

        fn message(&mut self, cx: &mut host::Cx<'_, Self::Message>, message: Self::Message) {
            <Desktop as host::App>::message(&mut self.0, cx, message);
        }

        fn timer_fired(&mut self, cx: &mut host::Cx<'_, Self::Message>, name: &str) {
            <Desktop as host::App>::timer_fired(&mut self.0, cx, name);
        }

        fn presented(&mut self, cx: &mut host::Cx<'_, Self::Message>, report: &host::Presented) {
            <Desktop as host::App>::presented(&mut self.0, cx, report);
        }

        fn damage_regions(&self) -> bool {
            <Desktop as host::App>::damage_regions(&self.0)
        }

        fn accessibility(
            &mut self,
            cx: &mut host::Cx<'_, Self::Message>,
            tree: &mut mdshared_ui::a11y::Tree,
        ) -> mdshared_ui::a11y::accesskit::NodeId {
            <Desktop as host::App>::accessibility(&mut self.0, cx, tree)
        }

        fn raw(&mut self, cx: &mut host::Cx<'_, Self::Message>, event: &winit::event::WindowEvent) {
            if let winit::event::WindowEvent::ScaleFactorChanged { scale_factor, .. } = event {
                apply(cx.window(), *scale_factor);
            }
            <Desktop as host::App>::raw(&mut self.0, cx, event);
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    #[cfg(unix)]
    if std::env::args_os().len() == 2
        && std::env::args_os().nth(1).as_deref()
            == Some(std::ffi::OsStr::new("--floating-progress"))
    {
        return inbound_desktop::run_floating_helper();
    }
    let Some(mut desktop) = Desktop::launch()? else {
        return Ok(());
    };
    desktop.dark = platform::system_is_dark();
    let config = host::Config::new("Inbound Download Manager")
        .file_drop_points(true)
        .size(1280., 800.)
        .min_size(700., 560.)
        .dark(desktop.dark);
    #[cfg(windows)]
    host::run(config, window_icon::App(desktop))?;
    #[cfg(not(windows))]
    host::run(config, desktop)?;
    Ok(())
}
