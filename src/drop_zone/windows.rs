//! Win32 drop zone: a top-most, non-activating tool window at the screen
//! edge that accepts files dropped from Explorer (WM_DROPFILES).

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use lan_mouse_ipc::Position;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BeginPaint, CreateFontW, CreateSolidBrush, DT_CENTER, DT_WORDBREAK, DeleteObject, DrawTextW,
    EndPaint, EnumDisplayMonitors, FillRect, GetMonitorInfoW, HDC, HFONT, HMONITOR, InvalidateRect,
    MONITORINFO, PAINTSTRUCT, SelectObject, SetBkMode, SetTextColor, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetCursorPos, GetMessageW, HWND_TOPMOST,
    LWA_ALPHA, MSG, RegisterClassW, SW_HIDE, SWP_NOACTIVATE, SWP_SHOWWINDOW,
    SetLayeredWindowAttributes, SetTimer, SetWindowPos, ShowWindow, TranslateMessage,
    WM_DISPLAYCHANGE, WM_DROPFILES, WM_PAINT, WM_TIMER, WNDCLASSW, WS_EX_ACCEPTFILES,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

use super::DropTarget;

/// thickness of the zone along the edge's normal
const ZONE_DEPTH: i32 = 150;
/// the zone appears once a drag gets this close to the edge
const TRIGGER_DISTANCE: i32 = 300;
/// how long the result of a drop stays visible
const MESSAGE_DURATION: Duration = Duration::from_millis(2500);
const POLL_INTERVAL_MS: u32 = 50;

struct State {
    target: DropTarget,
    /// monitor whose edge faces the other computer
    monitor: RECT,
    visible: bool,
    hovered: bool,
    /// result of the last drop: (text, is_error, since)
    message: Option<(String, bool, Instant)>,
    font: HFONT,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub(super) fn spawn(target: DropTarget) {
    let spawned = std::thread::Builder::new()
        .name("drop-zone".into())
        .spawn(move || {
            if let Err(e) = run(target) {
                log::warn!("drop zone failed: {e}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("could not start drop zone thread: {e}");
    }
}

fn run(target: DropTarget) -> windows::core::Result<()> {
    log::info!(
        "drop zone at the {:?} edge for {}",
        target.position,
        target.name
    );
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance.into(),
            lpszClassName: w!("lan-mouse-drop-zone"),
            ..Default::default()
        };
        RegisterClassW(&class);

        let font = CreateFontW(
            22,
            0,
            0,
            0,
            600,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            Default::default(),
            0,
            w!("Segoe UI"),
        );
        STATE.with_borrow_mut(|s| {
            *s = Some(State {
                monitor: facing_monitor(target.position),
                target,
                visible: false,
                hovered: false,
                message: None,
                font,
            })
        });

        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_ACCEPTFILES,
            w!("lan-mouse-drop-zone"),
            w!("Lan Mouse drop zone"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 235, LWA_ALPHA)?;
        SetTimer(Some(hwnd), 1, POLL_INTERVAL_MS, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_TIMER => update(hwnd),
        WM_PAINT => paint(hwnd),
        WM_DROPFILES => {
            let paths = unsafe { dropped_paths(HDROP(wparam.0 as _)) };
            // send outside of any STATE borrow: it may take a moment
            let result = super::send(paths);
            STATE.with_borrow_mut(|s| {
                if let Some(s) = s {
                    s.message = Some(match result {
                        Ok(status) => (status, false, Instant::now()),
                        Err(e) => (e, true, Instant::now()),
                    });
                }
            });
            unsafe {
                let _ = InvalidateRect(Some(hwnd), None, true);
            }
        }
        WM_DISPLAYCHANGE => STATE.with_borrow_mut(|s| {
            if let Some(s) = s {
                s.monitor = facing_monitor(s.target.position);
            }
        }),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
    LRESULT(0)
}

/// Show the zone while a drag is near the edge (or a drop result is
/// displayed), hide it otherwise.
fn update(hwnd: HWND) {
    let mut cursor = POINT::default();
    let dragging = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 };
    if unsafe { GetCursorPos(&mut cursor) }.is_err() {
        return;
    }
    // decide under the borrow, call into Win32 after it (SetWindowPos and
    // friends dispatch messages to window_proc synchronously)
    let Some((show, rect, repaint)) = STATE.with_borrow_mut(|s| {
        let s = s.as_mut()?;
        if s.message
            .as_ref()
            .is_some_and(|m| m.2.elapsed() > MESSAGE_DURATION)
        {
            s.message = None;
        }
        let rect = zone_rect(s.target.position, &s.monitor);
        let near = dragging && near_edge(s.target.position, &s.monitor, cursor);
        let show = near || s.message.is_some();
        let hovered = show && contains(&rect, cursor);
        let repaint = hovered != s.hovered || (show && !s.visible);
        let changed = show != s.visible;
        s.visible = show;
        s.hovered = hovered;
        (changed || repaint).then_some((show, rect, repaint))
    }) else {
        return;
    };
    unsafe {
        if show {
            let _ = SetWindowPos(
                hwnd,
                Some(HWND_TOPMOST),
                rect.left,
                rect.top,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        } else {
            let _ = ShowWindow(hwnd, SW_HIDE);
        }
        if repaint {
            let _ = InvalidateRect(Some(hwnd), None, true);
        }
    }
}

fn paint(hwnd: HWND) {
    let content = STATE.with_borrow(|s| {
        s.as_ref().map(|s| {
            let (text, background) = match &s.message {
                Some((text, true, _)) => (text.clone(), rgb(170, 40, 40)),
                Some((text, false, _)) => (format!("✓ {text}"), rgb(30, 130, 70)),
                None if s.hovered => (
                    format!("Drop to send to\n{}", s.target.name),
                    rgb(0, 103, 192),
                ),
                None => (format!("Send to\n{}", s.target.name), rgb(40, 40, 48)),
            };
            (text, background, s.font)
        })
    });
    let Some((text, background, font)) = content else {
        return;
    };
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let hdc: HDC = BeginPaint(hwnd, &mut ps);
        let mut client = RECT::default();
        let _ = windows::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd, &mut client);
        let brush = CreateSolidBrush(background);
        FillRect(hdc, &client, brush);
        let _ = DeleteObject(brush.into());

        let previous_font = SelectObject(hdc, font.into());
        SetBkMode(hdc, TRANSPARENT);
        SetTextColor(hdc, rgb(255, 255, 255));
        // roughly vertically centered block of text with some padding
        let mut text_rect = RECT {
            left: client.left + 12,
            right: client.right - 12,
            top: client.top + (client.bottom - client.top) / 2 - 40,
            bottom: client.bottom - 12,
        };
        let mut wide: Vec<u16> = text.encode_utf16().collect();
        DrawTextW(hdc, &mut wide, &mut text_rect, DT_CENTER | DT_WORDBREAK);
        SelectObject(hdc, previous_font);
        let _ = EndPaint(hwnd, &ps);
    }
}

unsafe fn dropped_paths(drop: HDROP) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    unsafe {
        let count = DragQueryFileW(drop, u32::MAX, None);
        for i in 0..count {
            let len = DragQueryFileW(drop, i, None) as usize;
            let mut buf = vec![0u16; len + 1];
            let written = DragQueryFileW(drop, i, Some(&mut buf)) as usize;
            paths.push(PathBuf::from(String::from_utf16_lossy(&buf[..written])));
        }
        DragFinish(drop);
    }
    paths
}

/// The monitor at the outermost position towards `position`
/// (e.g. the right-most one for `Right`).
fn facing_monitor(position: Position) -> RECT {
    unsafe extern "system" fn collect(
        monitor: HMONITOR,
        _: HDC,
        _: *mut RECT,
        data: LPARAM,
    ) -> windows::core::BOOL {
        let monitors = unsafe { &mut *(data.0 as *mut Vec<RECT>) };
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
            monitors.push(info.rcMonitor);
        }
        true.into()
    }
    let mut monitors: Vec<RECT> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(collect),
            LPARAM(&mut monitors as *mut Vec<RECT> as isize),
        );
    }
    let key = |r: &RECT| match position {
        Position::Right => r.right,
        Position::Left => -r.left,
        Position::Bottom => r.bottom,
        Position::Top => -r.top,
    };
    monitors.into_iter().max_by_key(key).unwrap_or(RECT {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1080,
    })
}

/// Centered on the edge, covering half of its length.
fn zone_rect(position: Position, m: &RECT) -> RECT {
    let (w, h) = (m.right - m.left, m.bottom - m.top);
    let (along_v, along_h) = (h / 2, w / 2);
    let (top, left) = (m.top + (h - along_v) / 2, m.left + (w - along_h) / 2);
    match position {
        Position::Right => RECT {
            left: m.right - ZONE_DEPTH,
            right: m.right,
            top,
            bottom: top + along_v,
        },
        Position::Left => RECT {
            left: m.left,
            right: m.left + ZONE_DEPTH,
            top,
            bottom: top + along_v,
        },
        Position::Top => RECT {
            left,
            right: left + along_h,
            top: m.top,
            bottom: m.top + ZONE_DEPTH,
        },
        Position::Bottom => RECT {
            left,
            right: left + along_h,
            top: m.bottom - ZONE_DEPTH,
            bottom: m.bottom,
        },
    }
}

fn near_edge(position: Position, m: &RECT, p: POINT) -> bool {
    let on_monitor = p.x >= m.left && p.x < m.right && p.y >= m.top && p.y < m.bottom;
    on_monitor
        && match position {
            Position::Right => p.x >= m.right - TRIGGER_DISTANCE,
            Position::Left => p.x < m.left + TRIGGER_DISTANCE,
            Position::Bottom => p.y >= m.bottom - TRIGGER_DISTANCE,
            Position::Top => p.y < m.top + TRIGGER_DISTANCE,
        }
}

fn contains(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}
