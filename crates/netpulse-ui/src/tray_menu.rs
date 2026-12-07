//! Custom Windows 11 Fluent Acrylic tray context menu.
//! Compact 28-DIP row height matching native Win11 context menus, uniform monochrome
//! glyphs (zero emoji fallback), exact height calculation (never clips bottom items),
//! inline expandable submenus, Esc/blur dismissal, and DPI-safe screen clamping.

#![cfg(windows)]

use std::sync::Arc;
use std::sync::mpsc::Sender;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use netpulse_core::{TaskbarAnchor, TouchGuardMode};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows::Win32::Foundation::HWND;

use crate::design::{DesignTokens, anchor_label_zh, touch_guard_label_zh};
use crate::runtime::AppRuntime;
use crate::system_integration::{apply_window_backdrop, position_popup_window};
use crate::tray::TrayCommand;

pub const TRAY_MENU_WIDTH_DIP: f32 = 218.0;
// Exact height: 9 rows * 28 + 2 dividers * 9 + 12 padding + 10 gaps + 14 safety = 306 DIP
const BASE_MENU_HEIGHT_DIP: f32 = 306.0;
const SUBMENU_EXTRA_GUARD_DIP: f32 = 90.0;
const SUBMENU_EXTRA_DOCK_DIP: f32 = 64.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpandedSubmenu {
    None,
    TouchGuard,
    DockPosition,
}

pub struct TrayMenuView {
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    anchor_x: i32,
    anchor_y: i32,
    hwnd: Option<isize>,
    expanded: ExpandedSubmenu,
    focus_handle: FocusHandle,
}

impl TrayMenuView {
    pub fn new(
        runtime: Arc<AppRuntime>,
        tray_tx: Sender<TrayCommand>,
        anchor_x: i32,
        anchor_y: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let settings = runtime.settings_snapshot();
        let tokens = DesignTokens::from_settings(&settings);
        let mut raw_hwnd = None;
        if let Ok(handle) = window.window_handle()
            && let RawWindowHandle::Win32(h) = handle.as_raw()
        {
            let hwnd = HWND(h.hwnd.get() as _);
            raw_hwnd = Some(hwnd.0 as isize);
            apply_window_backdrop(hwnd, tokens.dark, true);
            position_popup_window(
                hwnd,
                anchor_x,
                anchor_y,
                TRAY_MENU_WIDTH_DIP,
                BASE_MENU_HEIGHT_DIP,
                false,
            );
        }

        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        // Dismiss cleanly when user clicks outside the popup menu.
        cx.observe_window_activation(window, |_this, window, _cx| {
            if !window.is_window_active() {
                window.remove_window();
            }
        })
        .detach();

        Self {
            runtime,
            tray_tx,
            anchor_x,
            anchor_y,
            hwnd: raw_hwnd,
            expanded: ExpandedSubmenu::None,
            focus_handle,
        }
    }

    fn sync_popup_height(&self) {
        let h = BASE_MENU_HEIGHT_DIP
            + match self.expanded {
                ExpandedSubmenu::None => 0.0,
                ExpandedSubmenu::TouchGuard => SUBMENU_EXTRA_GUARD_DIP,
                ExpandedSubmenu::DockPosition => SUBMENU_EXTRA_DOCK_DIP,
            };
        if let Some(raw) = self.hwnd {
            position_popup_window(
                HWND(raw as *mut _),
                self.anchor_x,
                self.anchor_y,
                TRAY_MENU_WIDTH_DIP,
                h,
                false,
            );
        }
    }

    fn menu_item(
        id: impl Into<ElementId>,
        glyph: &'static str,
        label: &str,
        trailing: Option<String>,
        accent_glyph: Option<u32>,
        danger: bool,
        compact: bool,
        tokens: &DesignTokens,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Stateful<Div> {
        let hover_bg = if tokens.dark { 0x2F3B4A } else { 0xE6EEF6 };
        let fg = if danger {
            tokens.danger
        } else {
            tokens.text_primary
        };
        let g_color = accent_glyph.unwrap_or(if danger {
            tokens.danger
        } else {
            tokens.text_secondary
        });
        let row_h = if compact { 25.0 } else { 28.0 };

        div()
            .id(id)
            .w_full()
            .h(px(row_h))
            .px(px(10.0))
            .rounded(px(6.0))
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .cursor_pointer()
            .hover(move |s| s.bg(rgb(hover_bg)))
            .on_click(on_click)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .w(px(14.0))
                            .text_center()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(g_color))
                            .child(glyph),
                    )
                    .child(
                        div()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(fg))
                            .child(label.to_string()),
                    ),
            )
            .when_some(trailing, |d, t| {
                d.child(
                    div()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(tokens.text_secondary))
                        .child(t),
                )
            })
    }

    fn divider(tokens: &DesignTokens) -> Div {
        div()
            .w_full()
            .h(px(1.0))
            .my(px(4.0))
            .bg(rgb(tokens.border_subtle))
    }
}

impl Render for TrayMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let settings = self.runtime.settings_snapshot();
        let tokens = DesignTokens::from_settings(&settings);
        let surface_bg = if tokens.dark {
            rgba(0x1F2732F2)
        } else {
            rgba(0xF8FAFCF5)
        };
        let sub_bg = if tokens.dark { 0x171E28 } else { 0xEDF2F7 };

        let locked = settings.taskbar.lock_position;
        let enabled = settings.taskbar.enabled;
        let guard_mode = settings.taskbar.touch_guard;
        let anchor = settings.taskbar.anchor;

        // Full-bleed surface so DWM DWMWCP_ROUND provides crisp native Win11 corners without double borders.
        let mut list = div()
            .id("tray-menu-root")
            .track_focus(&self.focus_handle)
            .size_full()
            .p(px(6.0))
            .bg(surface_bg)
            .flex()
            .flex_col()
            .gap(px(1.0))
            .on_key_down(cx.listener(|_this, ev: &KeyDownEvent, window, _cx| {
                if ev.keystroke.key == "escape" {
                    window.remove_window();
                }
            }))
            .child(Self::menu_item(
                "tm-open-main",
                "□",
                "打开主窗口",
                None,
                Some(tokens.accent),
                false,
                false,
                &tokens,
                cx.listener(|this, _, window, _cx| {
                    let _ = this.tray_tx.send(TrayCommand::OpenOverview);
                    window.remove_window();
                }),
            ))
            .child(Self::menu_item(
                "tm-open-hist",
                "≡",
                "历史流量",
                None,
                Some(tokens.download),
                false,
                false,
                &tokens,
                cx.listener(|this, _, window, _cx| {
                    let _ = this.tray_tx.send(TrayCommand::OpenHistory);
                    window.remove_window();
                }),
            ))
            .child(Self::menu_item(
                "tm-open-set",
                "⋯",
                "偏好设置",
                None,
                None,
                false,
                false,
                &tokens,
                cx.listener(|this, _, window, _cx| {
                    let _ = this.tray_tx.send(TrayCommand::OpenSettings);
                    window.remove_window();
                }),
            ))
            .child(Self::divider(&tokens))
            .child(Self::menu_item(
                "tm-sub-guard",
                "◦",
                "防误触",
                Some(if self.expanded == ExpandedSubmenu::TouchGuard {
                    "▾".into()
                } else {
                    format!("{} ›", touch_guard_label_zh(guard_mode))
                }),
                None,
                false,
                false,
                &tokens,
                cx.listener(|this, _, _, cx| {
                    this.expanded = if this.expanded == ExpandedSubmenu::TouchGuard {
                        ExpandedSubmenu::None
                    } else {
                        ExpandedSubmenu::TouchGuard
                    };
                    this.sync_popup_height();
                    cx.notify();
                }),
            ));

        if self.expanded == ExpandedSubmenu::TouchGuard {
            let mut sub = div()
                .mx(px(4.0))
                .my(px(2.0))
                .p(px(3.0))
                .rounded(px(6.0))
                .bg(rgb(sub_bg))
                .flex()
                .flex_col()
                .gap(px(1.0));
            for mode in [
                TouchGuardMode::SmartGuard,
                TouchGuardMode::FullPassthrough,
                TouchGuardMode::FreeInteract,
            ] {
                let checked = guard_mode == mode;
                sub = sub.child(Self::menu_item(
                    ("tm-guard-opt", mode as usize),
                    if checked { "✓" } else { " " },
                    touch_guard_label_zh(mode),
                    None,
                    if checked { Some(tokens.accent) } else { None },
                    false,
                    true,
                    &tokens,
                    cx.listener(move |this, _, window, _cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.touch_guard = mode;
                            s.taskbar.mouse_passthrough = mode == TouchGuardMode::FullPassthrough;
                        });
                        window.remove_window();
                    }),
                ));
            }
            list = list.child(sub);
        }

        list = list
            .child(Self::menu_item(
                "tm-lock",
                if locked { "✓" } else { " " },
                "位置锁定",
                None,
                if locked { Some(tokens.accent) } else { None },
                false,
                false,
                &tokens,
                cx.listener(|this, _, window, _cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.lock_position = !s.taskbar.lock_position;
                    });
                    window.remove_window();
                }),
            ))
            .child(Self::menu_item(
                "tm-show",
                if enabled { "✓" } else { " " },
                "显示监控",
                None,
                if enabled { Some(tokens.upload) } else { None },
                false,
                false,
                &tokens,
                cx.listener(|this, _, window, _cx| {
                    this.runtime.update_settings(|s| {
                        s.taskbar.enabled = !s.taskbar.enabled;
                    });
                    window.remove_window();
                }),
            ))
            .child(Self::menu_item(
                "tm-sub-dock",
                "↔",
                "停靠位置",
                Some(if self.expanded == ExpandedSubmenu::DockPosition {
                    "▾".into()
                } else {
                    format!("{} ›", anchor_label_zh(anchor))
                }),
                None,
                false,
                false,
                &tokens,
                cx.listener(|this, _, _, cx| {
                    this.expanded = if this.expanded == ExpandedSubmenu::DockPosition {
                        ExpandedSubmenu::None
                    } else {
                        ExpandedSubmenu::DockPosition
                    };
                    this.sync_popup_height();
                    cx.notify();
                }),
            ));

        if self.expanded == ExpandedSubmenu::DockPosition {
            let mut sub = div()
                .mx(px(4.0))
                .my(px(2.0))
                .p(px(3.0))
                .rounded(px(6.0))
                .bg(rgb(sub_bg))
                .flex()
                .flex_col()
                .gap(px(1.0));
            for a in [TaskbarAnchor::TrayLeft, TaskbarAnchor::StartLeft] {
                let checked = anchor == a;
                sub = sub.child(Self::menu_item(
                    ("tm-dock-opt", a as usize),
                    if checked { "✓" } else { " " },
                    anchor_label_zh(a),
                    None,
                    if checked { Some(tokens.accent) } else { None },
                    false,
                    true,
                    &tokens,
                    cx.listener(move |this, _, window, _cx| {
                        this.runtime.update_settings(|s| {
                            s.taskbar.anchor = a;
                            s.taskbar.offset_x_dip = 0;
                        });
                        window.remove_window();
                    }),
                ));
            }
            list = list.child(sub);
        }

        list = list
            .child(Self::divider(&tokens))
            .child(Self::menu_item(
                "tm-save",
                "↓",
                "保存数据",
                None,
                None,
                false,
                false,
                &tokens,
                cx.listener(|this, _, window, _cx| {
                    this.runtime.flush_history();
                    window.remove_window();
                }),
            ))
            .child(Self::menu_item(
                "tm-exit",
                "×",
                "退出",
                None,
                None,
                true,
                false,
                &tokens,
                cx.listener(|this, _, window, _cx| {
                    let _ = this.tray_tx.send(TrayCommand::ExitApp);
                    window.remove_window();
                }),
            ));

        list
    }
}

/// Opens the custom Fluent Acrylic tray menu popup near screen `(screen_x, screen_y)`.
pub fn open_tray_menu_popup(
    runtime: Arc<AppRuntime>,
    tray_tx: Sender<TrayCommand>,
    screen_x: i32,
    screen_y: i32,
    cx: &mut App,
) -> Option<AnyWindowHandle> {
    let opts = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(0.0), px(0.0)),
            size(px(TRAY_MENU_WIDTH_DIP), px(BASE_MENU_HEIGHT_DIP)),
        ))),
        titlebar: None,
        focus: true,
        show: true,
        kind: WindowKind::PopUp,
        is_movable: false,
        is_resizable: false,
        is_minimizable: false,
        window_background: WindowBackgroundAppearance::Blurred,
        ..Default::default()
    };
    gpui_kit::open_window(opts, cx, move |window, cx| {
        cx.new(|cx| TrayMenuView::new(runtime, tray_tx, screen_x, screen_y, window, cx))
    })
    .ok()
    .map(|(h, _)| h)
}
