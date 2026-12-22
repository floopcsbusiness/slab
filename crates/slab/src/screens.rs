//! The screens of this computer.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{LPARAM, RECT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::EDD_GET_DEVICE_INTERFACE_NAME;
use windows::core::{BOOL, PCWSTR};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    /// Stays the same when the screen is plugged in again.
    pub id: String,
    pub name: String,
    /// Left, top, width, height.
    pub rect: [i32; 4],
    pub hz: u32,
    pub primary: bool,
}

fn text(s: &[u16]) -> String {
    String::from_utf16_lossy(&s[..s.iter().position(|c| *c == 0).unwrap_or(s.len())])
}

unsafe extern "system" fn add(h: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
    let list = unsafe { &mut *(out.0 as *mut Vec<Screen>) };
    let mut i = MONITORINFOEXW::default();
    i.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
    if !unsafe { GetMonitorInfoW(h, (&raw mut i).cast()) }.as_bool() {
        return true.into();
    }
    let device = PCWSTR(i.szDevice.as_ptr());
    let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
    let known = unsafe { EnumDisplayDevicesW(device, 0, &mut d, EDD_GET_DEVICE_INTERFACE_NAME) }.as_bool();
    let mut m = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
    let _ = unsafe { EnumDisplaySettingsW(device, ENUM_CURRENT_SETTINGS, &mut m) };
    let r = i.monitorInfo.rcMonitor;
    let short = text(&i.szDevice).trim_start_matches(r"\\.\").to_owned();
    list.push(Screen {
        id: if known && d.DeviceID[0] != 0 { text(&d.DeviceID) } else { short.clone() },
        name: short,
        rect: [r.left, r.top, r.right - r.left, r.bottom - r.top],
        hz: m.dmDisplayFrequency.max(1),
        primary: i.monitorInfo.dwFlags & 1 != 0,
    });
    true.into()
}

/// All screens, the main one first.
pub fn list() -> Vec<Screen> {
    // For trying out several screens with only one: `0,0,1280,1440;1280,0,1280,1440`
    if let Ok(t) = std::env::var("SLAB_SCREENS") {
        let screen = |(i, r): (usize, &str)| {
            let v: Vec<i32> = r.split(',').filter_map(|n| n.trim().parse().ok()).collect();
            Some(Screen { id: format!("test{i}"), name: format!("Test {i}"), rect: v.try_into().ok()?, hz: 60, primary: i == 0 })
        };
        return t.split(';').enumerate().filter_map(screen).collect();
    }
    let mut all: Vec<Screen> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(add), LPARAM(&raw mut all as isize)) };
    let names = names();
    for s in &mut all {
        if let Some(n) = names.get(&s.id.to_lowercase()) {
            s.name = n.clone();
        }
    }
    all.sort_by_key(|s| (!s.primary, s.rect[0], s.rect[1]));
    all
}

/// What the makers call their screens, by device path.
fn names() -> HashMap<String, String> {
    let mut out = HashMap::new();
    unsafe {
        let (mut np, mut nm) = (0, 0);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm).is_err() {
            return out;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None).is_err() {
            return out;
        }
        for p in &paths[..np as usize] {
            let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
            t.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
            t.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
            t.header.adapterId = p.targetInfo.adapterId;
            t.header.id = p.targetInfo.id;
            let name = (DisplayConfigGetDeviceInfo(&mut t.header) == 0).then(|| text(&t.monitorFriendlyDeviceName)).filter(|n| !n.is_empty());
            if let Some(n) = name {
                out.insert(text(&t.monitorDevicePath).to_lowercase(), n);
            }
        }
    }
    out
}
