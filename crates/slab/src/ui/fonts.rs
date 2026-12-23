//! Letters DM Mono does not have come from the fonts of Windows. They are only looked at, not copied into memory.
use egui::epaint::text::{FallbackRequest, FontInsert, FontPriority, InsertFontFamily};
use super::look::Look;
use egui::{Context, FontData, FontDefinitions, FontFamily};
use skrifa::MetadataProvider;
use std::sync::Arc;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_READ, GetFileSizeEx, OPEN_EXISTING};
use windows::Win32::System::Memory::{CreateFileMappingW, FILE_MAP_READ, MapViewOfFile, PAGE_READONLY};
use windows::core::HSTRING;

const FILES: [&str; 11] =
    ["segoeui.ttf", "seguisym.ttf", "YuGothM.ttc", "msyh.ttc", "malgun.ttf", "seguiemj.ttf", "Nirmala.ttc", "LeelawUI.ttf", "ebrima.ttf", "gadugi.ttf", "seguihis.ttf"];

/// A file as memory. Stays until the program ends, because the interface keeps its fonts that long too.
struct Mapped(&'static [u8]);
impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        self.0
    }
}

fn map(path: &str) -> Option<Mapped> {
    unsafe {
        let f = CreateFileW(&HSTRING::from(path), FILE_GENERIC_READ.0, FILE_SHARE_READ, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None).ok()?;
        let mut size = 0;
        let m = GetFileSizeEx(f, &mut size).and_then(|_| CreateFileMappingW(f, None, PAGE_READONLY, 0, 0, None));
        let _ = CloseHandle(f);
        let m = m.ok()?;
        let at = MapViewOfFile(m, FILE_MAP_READ, 0, 0, 0);
        let _ = CloseHandle(m);
        (!at.Value.is_null()).then(|| Mapped(std::slice::from_raw_parts(at.Value.cast(), size as usize)))
    }
}

/// The typeface of a style. Those of Windows are used where they are, DM Mono otherwise.
pub fn set(ctx: &Context, look: Look) {
    let own: [&'static [u8]; 2] = [include_bytes!("../../assets/fonts/DMMono-Regular.ttf"), include_bytes!("../../assets/fonts/DMMono-Medium.ttf")];
    let from_windows = match look {
        Look::Slab => None,
        Look::Rail | Look::Cover => Some(["segoeui.ttf", "seguisb.ttf"]),
        Look::Terminal => Some(["consola.ttf", "consolab.ttf"]),
    };
    let folder = std::env::var("WINDIR").unwrap_or(r"C:\Windows".into());
    let mut fonts = FontDefinitions::empty();
    for (i, name) in ["regular", "medium"].into_iter().enumerate() {
        let theirs = from_windows.and_then(|f| map(&format!(r"{folder}\Fonts\{}", f[i])));
        let mut data = theirs.map_or_else(|| FontData::from_static(own[i]), |m| FontData::from_static(m.0));
        if look == Look::Terminal {
            // Consolas sits high in its line.
            data.tweak.y_offset_factor = 0.14;
        }
        fonts.font_data.insert(name.into(), Arc::new(data));
    }
    fonts.families.insert(FontFamily::Proportional, vec!["regular".into()]);
    fonts.families.insert(FontFamily::Monospace, vec!["regular".into()]);
    fonts.families.insert(FontFamily::Name("medium".into()), vec!["medium".into(), "regular".into()]);
    ctx.set_fonts(fonts);
}

pub fn find(r: &FallbackRequest) -> Option<FontInsert> {
    let c = r.cluster.chars().next()?;
    let folder = std::env::var("WINDIR").unwrap_or(r"C:\Windows".into());
    FILES.iter().find_map(|name| {
        let data = map(&format!(r"{folder}\Fonts\{name}"))?;
        skrifa::FontRef::from_index(data.0, 0).ok()?.charmap().map(c)?;
        let families = [FontFamily::Proportional, FontFamily::Monospace, FontFamily::Name("medium".into())];
        let families = families.into_iter().map(|family| InsertFontFamily { family, priority: FontPriority::Lowest }).collect();
        Some(FontInsert::new(name, FontData::from_blob(Arc::new(data), 0), families))
    })
}
