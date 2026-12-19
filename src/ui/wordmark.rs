//! The lettering used on the earlier Hermes Desktop welcome screen.
//! Use an installed font within this process. No network request or system
//! font installation, including when a machine has no Desktop checkout.
use gtk4::{cairo, glib, prelude::*};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const TITLE: &str = "CADUCEUS";
const FILE: &str = "Collapse-Bold.woff2";

fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(font) = std::env::var_os("CADUCEUS_DISPLAY_FONT") {
        paths.push(font.into());
    }
    paths.push(glib::user_data_dir().join("caduceus/fonts").join(FILE));
    let home = std::env::var_os("HERMES_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| glib::home_dir().join(".hermes"));
    let repo = home.join("hermes-agent");
    for modules in [
        repo.join("apps/desktop/node_modules"),
        repo.join("node_modules"),
    ] {
        paths.push(modules.join("@nous-research/ui/dist/fonts").join(FILE));
        // pnpm can keep the older Desktop build's dependency in its store
        // without exposing it through the current package's symlinks.
        if let Ok(store) = modules.join(".pnpm").read_dir() {
            let mut versions: Vec<_> = store
                .flatten()
                .filter(|e| {
                    e.file_name()
                        .to_string_lossy()
                        .starts_with("@nous-research+ui@")
                })
                .map(|e| e.path())
                .collect();
            versions.sort();
            paths.extend(versions.into_iter().rev().map(|pkg| {
                pkg.join("node_modules/@nous-research/ui/dist/fonts")
                    .join(FILE)
            }));
        }
    }
    // Managed installs keep their workspace in a per-environment directory.
    if let Ok(installs) = home.join("installs").read_dir() {
        for install in installs.flatten() {
            for modules in [
                install
                    .path()
                    .join("environments")
                    .join("workspace")
                    .join("node_modules"),
                install.path().join("workspace/node_modules"),
            ] {
                paths.push(modules.join("@nous-research/ui/dist/fonts").join(FILE));
            }
        }
    }
    paths
}

/// Pango cannot enumerate WOFF2 faces, so decode the packaged webfont once
/// into the user cache and hand Fontconfig a real TrueType file.
fn decoded(path: &Path) -> Option<PathBuf> {
    if path.extension().and_then(|e| e.to_str()) != Some("woff2") {
        return Some(path.to_path_buf());
    }
    let cache = glib::user_cache_dir()
        .join("caduceus/fonts")
        .join("Collapse-Bold.ttf");
    if let (Ok(src), Ok(dst)) = (std::fs::metadata(path), std::fs::metadata(&cache)) {
        if let (Ok(a), Ok(b)) = (src.modified(), dst.modified()) {
            if b >= a {
                return Some(cache);
            }
        }
    }
    let bytes = std::fs::read(path).ok()?;
    let ttf = woff2_patched::convert_woff2_to_ttf(&mut &bytes[..]).ok()?;
    for target in [
        cache,
        std::env::temp_dir().join("caduceus-Collapse-Bold.ttf"),
    ] {
        if let Some(dir) = target.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&target, &ttf).is_ok() {
            return Some(target);
        }
    }
    None
}

fn register(path: &Path) -> bool {
    use std::ffi::{c_int, c_void, CString};
    use std::os::unix::ffi::OsStrExt;
    #[link(name = "fontconfig")]
    extern "C" {
        fn FcConfigAppFontAddFile(config: *mut c_void, file: *const u8) -> c_int;
    }
    let Some(path) = decoded(path) else {
        return false;
    };
    if !path.is_file() {
        return false;
    }
    let Ok(path) = CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: null selects the current Fontconfig configuration. Fontconfig
    // consumes the NUL-terminated native path synchronously and never owns it.
    unsafe { FcConfigAppFontAddFile(std::ptr::null_mut(), path.as_ptr().cast()) != 0 }
}

fn display_family(area: &gtk4::DrawingArea) -> &'static str {
    static FAMILY: OnceLock<&str> = OnceLock::new();
    FAMILY.get_or_init(|| {
        let registered = candidates().iter().any(|f| register(f));
        let installed = area
            .pango_context()
            .list_families()
            .iter()
            .any(|f| f.name() == "Collapse");
        if !registered && !installed {
            tracing::warn!("Collapse is unavailable; Fontconfig will substitute it");
        }
        // The prompt asks for Collapse on every install. Fontconfig resolves
        // the registered app font when present and picks a sans substitute
        // instead of silently switching the wordmark to a serif face.
        "Collapse"
    })
}

/// Fit the ink bounds, including tracking, so bearings don't shift the title.
pub fn lettering() -> gtk4::DrawingArea {
    let area = gtk4::DrawingArea::builder()
        .content_height(80)
        .hexpand(true)
        .css_classes(["hermes-wordmark"])
        .accessible_role(gtk4::AccessibleRole::Heading)
        .build();
    area.update_property(&[gtk4::accessible::Property::Label(TITLE)]);
    let family = display_family(&area);
    area.set_draw_func(move |w, cr, width, height| {
        if width <= 0 || height <= 0 {
            return;
        }
        let color = w.color();
        cr.set_source_rgba(
            color.red() as f64,
            color.green() as f64,
            color.blue() as f64,
            color.alpha() as f64,
        );
        cr.select_font_face(family, cairo::FontSlant::Normal, cairo::FontWeight::Bold);
        cr.set_font_size(100.);
        let Ok((mut glyphs, _)) = cr.scaled_font().text_to_glyphs(0., 0., TITLE) else {
            return;
        };
        let tracking = if family == "Collapse" { 8. } else { 2. };
        for (i, g) in glyphs.iter_mut().enumerate() {
            g.set_x(g.x() + i as f64 * tracking)
        }
        let bounds = cr.scaled_font().glyph_extents(&glyphs);
        if bounds.width() <= 0. || bounds.height() <= 0. {
            return;
        }
        let scale =
            (width as f64 * 0.84 / bounds.width()).min(height as f64 * 0.82 / bounds.height());
        cr.translate(width as f64 * 0.5, height as f64 * 0.5);
        cr.scale(scale, scale);
        cr.translate(
            -bounds.x_bearing() - bounds.width() / 2.,
            -bounds.y_bearing() - bounds.height() / 2.,
        );
        let _ = cr.show_glyphs(&glyphs);
    });
    area
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_collapse_asset_decodes_to_truetype() {
        let Some(source) = candidates().into_iter().find(|path| path.is_file()) else {
            return;
        };
        let ttf = decoded(&source).expect("decoded font");
        assert!(ttf.is_file());
        assert!(std::fs::metadata(&ttf).map(|m| m.len()).unwrap_or(0) > 1_000);
    }
}
