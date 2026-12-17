use crate::app::App;
use muda::accelerator::{Accelerator, Code, Modifiers, CMD_OR_CTRL};
use muda::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use strata_core::number;
use strata_core::LiveSample;
use tray_icon::{Icon, TrayIconBuilder};

impl App {
    pub(crate) fn configure_menu(&mut self) {
        if self.testing {
            return;
        }
        let menu = Menu::new();
        let primary = Submenu::new("Strata", true);
        let about = PredefinedMenuItem::about(Some("Strata について"), None);
        let check_update = MenuItem::with_id("check-update", "アップデートを確認…", true, None);
        let settings = MenuItem::with_id(
            "settings",
            "設定…",
            true,
            Some(Accelerator::new(CMD_OR_CTRL, Code::Comma)),
        );
        let hide = PredefinedMenuItem::hide(Some("Strata を隠す"));
        let quit = MenuItem::with_id(
            "quit",
            "Strata を終了",
            true,
            Some(Accelerator::new(CMD_OR_CTRL, Code::KeyQ)),
        );
        let _ = primary.append(&about);
        let _ = primary.append(&check_update);
        let _ = primary.append(&settings);
        let _ = primary.append(&PredefinedMenuItem::separator());
        let _ = primary.append(&hide);
        let _ = primary.append(&PredefinedMenuItem::separator());
        let _ = primary.append(&quit);
        let _ = menu.append(&primary);

        let file = Submenu::new("ファイル", true);
        let rescan = MenuItem::with_id(
            "rescan",
            "再スキャン",
            true,
            Some(Accelerator::new(CMD_OR_CTRL, Code::KeyR)),
        );
        let search = MenuItem::with_id(
            "search",
            "検索",
            true,
            Some(Accelerator::new(CMD_OR_CTRL, Code::KeyF)),
        );
        let close = MenuItem::with_id(
            "close",
            "ウインドウを閉じる",
            true,
            Some(Accelerator::new(CMD_OR_CTRL, Code::KeyW)),
        );
        let _ = file.append(&rescan);
        let _ = file.append(&search);
        let _ = file.append(&close);
        let _ = menu.append(&file);

        let edit = Submenu::new("編集", true);
        let undo = PredefinedMenuItem::undo(Some("取り消す"));
        let cut = PredefinedMenuItem::cut(Some("切り取り"));
        let copy = PredefinedMenuItem::copy(Some("コピー"));
        let paste = PredefinedMenuItem::paste(Some("貼り付け"));
        let select_all = PredefinedMenuItem::select_all(Some("すべて選択"));
        let _ = edit.append(&undo);
        let _ = edit.append(&cut);
        let _ = edit.append(&copy);
        let _ = edit.append(&paste);
        let _ = edit.append(&select_all);
        let _ = menu.append(&edit);

        let window = Submenu::new("ウインドウ", true);
        let show = MenuItem::with_id(
            "show",
            "Strata を表示",
            true,
            Some(Accelerator::new(CMD_OR_CTRL, Code::Digit0)),
        );
        let minimize = PredefinedMenuItem::minimize(Some("しまう"));
        let zoom = PredefinedMenuItem::zoom(Some("拡大／縮小"));
        let _ = window.append(&show);
        let _ = window.append(&minimize);
        let _ = window.append(&zoom);
        if self.dev_mode {
            let reload = MenuItem::with_id(
                "reload-ui",
                "画面を再読み込み",
                true,
                Some(Accelerator::new(
                    CMD_OR_CTRL | Modifiers::SHIFT,
                    Code::KeyR,
                )),
            );
            let _ = window.append(&PredefinedMenuItem::separator());
            let _ = window.append(&reload);
        }
        let _ = menu.append(&window);

        #[cfg(target_os = "macos")]
        {
            menu.init_for_nsapp();
        }
        #[cfg(target_os = "windows")]
        {
            use tao::platform::windows::WindowExtWindows;
            if let Some(window) = &self.window {
                let _ = unsafe { menu.init_for_hwnd(window.hwnd()) };
            }
        }
        self.app_menu = Some(menu);
    }

    pub(crate) fn configure_status(&mut self) {
        if self.testing {
            return;
        }
        if self.agent_running() {
            self.tray = None;
            return;
        }
        if !self.settings.menu {
            self.tray = None;
            return;
        }
        if self.tray.is_some() {
            return;
        }
        let menu = Menu::new();
        let show = MenuItem::with_id("show", "Strata を表示", true, None);
        let rescan = MenuItem::with_id("rescan", "再スキャン", true, None);
        let settings = MenuItem::with_id("settings", "設定…", true, None);
        let quit = MenuItem::with_id("quit", "終了", true, None);
        let _ = menu.append(&show);
        let _ = menu.append(&rescan);
        let _ = menu.append(&settings);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit);
        let size = 22u32;
        let Ok(icon) = Icon::from_rgba(tray_icon_rgba(size), size, size) else {
            return;
        };
        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("Strata")
            .with_menu_on_left_click(true);
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);
        if let Ok(tray) = builder.build() {
            self.tray = Some(tray);
            if let Some(live) = self.live.clone() {
                self.update_status_tray(&live);
            }
        }
    }

    pub(crate) fn update_status_tray(&mut self, data: &LiveSample) {
        let Some(tray) = &self.tray else {
            return;
        };
        #[cfg(target_os = "macos")]
        {
            let ram = data.used as f64 / data.physical.max(1) as f64 * 100.0;
            tray.set_title(Some(format!(" {:.0}%", ram)));
        }
        let cpu = data.cpu.unwrap_or(0.0) as i64;
        let tooltip = format!(
            "メモリ {} ・ CPU {}% ・ 空き {}",
            number(data.used),
            cpu,
            number(data.free)
        );
        let _ = tray.set_tooltip(Some(tooltip));
    }

    pub(crate) fn handle_menu(&mut self, id: &str) {
        match id {
            "show" => self.show(),
            "rescan" => self.start_scan(),
            "settings" => {
                self.show();
                self.navigate("settings");
            }
            "check-update" => {
                self.show();
                self.navigate("settings");
                self.start_update_check();
            }
            "reload-ui" => {
                if self.dev_mode {
                    if let Some(webview) = &self.webview {
                        self.ready = false;
                        let _ = webview.evaluate_script("window.location.reload()");
                    }
                }
            }
            "search" => {
                self.show();
                self.navigate("search");
            }
            "close" => self.close_window(),
            "quit" => self.request_quit(),
            _ => {}
        }
    }
}

fn tray_icon_rgba(size: u32) -> Vec<u8> {
    let s = size as f64;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let (red, green, blue) = if cfg!(target_os = "macos") {
        (0u8, 0u8, 0u8)
    } else {
        (232u8, 241u8, 255u8)
    };
    let body_half = s * 0.30;
    let body_radius = s * 0.08;
    let pin_y = [-0.18 * s, -0.06 * s, 0.06 * s, 0.18 * s];
    let pin_thickness = (s / 11.0).max(1.0);
    let pin_inner = body_half - 1.0;
    let pin_outer = s * 0.43;
    for y in 0..size {
        for x in 0..size {
            let px = x as f64 - (s - 1.0) / 2.0;
            let py = y as f64 - (s - 1.0) / 2.0;
            let ax = px.abs();
            let ay = py.abs();
            let corner = body_half - body_radius;
            let inside_body = if ax <= corner || ay <= corner {
                ax <= body_half && ay <= body_half
            } else {
                (ax - corner).powi(2) + (ay - corner).powi(2) <= body_radius.powi(2)
            };
            let mut inside_pin = false;
            for center in pin_y {
                if (py - center).abs() <= pin_thickness / 2.0
                    && ax >= pin_inner
                    && ax <= pin_outer
                {
                    inside_pin = true;
                }
            }
            if inside_body || inside_pin {
                let index = ((y * size + x) * 4) as usize;
                rgba[index] = red;
                rgba[index + 1] = green;
                rgba[index + 2] = blue;
                rgba[index + 3] = 255;
            }
        }
    }
    rgba
}

