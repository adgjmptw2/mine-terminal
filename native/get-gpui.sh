#!/bin/sh
# Copy gpui 0.3.0 from the cargo registry into vendor/gpui, skip its .rc compile (windows-gnu has no windres),
# count file drops as pointer input (window.rs), and wrap Korean at spaces (line_wrapper.rs).
set -e
cd "$(dirname "$0")"
G=$(ls -d "${CARGO_HOME:-$HOME/.cargo}"/registry/src/*/gpui-0.3.0 2>/dev/null | head -1)
# Nothing fetched yet: keep the working copy (run `cargo fetch` first). The new copy replaces the old only once made.
if [ -z "$G" ] || [ ! -f "$G/build.rs" ]; then echo "gpui-0.3.0 not in the cargo registry: run cargo fetch" >&2; exit 1; fi
# Patched in a new copy first; it replaces the working one only after the patch went in.
mkdir -p vendor && rm -rf vendor/gpui.new && cp -r "$G" vendor/gpui.new
python - <<'PY'
p = "vendor/gpui.new/build.rs"
s = open(p, encoding="utf-8").read()
old = """    embed_resource::compile(rc_file, embed_resource::ParamsIncludeDirs([resource_dir]))
        .manifest_required()
        .unwrap();"""
new = """    // mine-native: windows-gnu has no resource compiler (windres). The app embeds the same manifest itself
    // (native/build.rs, embed-manifest): on gnu the resource step is skipped, elsewhere it runs as before.
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("gnu") {
        return;
    }
    embed_resource::compile(rc_file, embed_resource::ParamsIncludeDirs([resource_dir]))
        .manifest_required()
        .unwrap();"""
assert s.count(old) == 1, "gpui build.rs changed: update get-gpui.sh"
open(p, "w", encoding="utf-8").write(s.replace(old, new))
# A file dragged in from Explorer counts as pointer input (else a drop right after typing hits nothing: step 4 smoke).
p = "vendor/gpui.new/src/window.rs"
s = open(p, encoding="utf-8").read()
old = """            PlatformInput::MouseMove(_) | PlatformInput::MouseDown(_) => InputModality::Mouse,"""
new = """            // mine-native: a file dragged in from Explorer is pointer input too. Windows sends no mouse moves during
            // the drag, so after typing the window stayed "keyboard" and no element counted as hovered: the drop was lost.
            PlatformInput::MouseMove(_) | PlatformInput::MouseDown(_) | PlatformInput::FileDrop(_) => InputModality::Mouse,"""
assert s.count(old) == 1, "gpui window.rs changed: update get-gpui.sh"
open(p, "w", encoding="utf-8").write(s.replace(old, new))
# Korean wraps at spaces (CSS word-break: keep-all), not between any two syllables.
p = "vendor/gpui.new/src/text_system/line_wrapper.rs"
s = open(p, encoding="utf-8").read()
old = """    pub(crate) fn break_indices(text: &str) -> impl Iterator<Item = usize> {
        icu_segmenter::LineSegmenter::new_for_non_complex_scripts(Default::default())
            .segment_str(text)
    }"""
new = """    ///
    /// mine-native: CSS `word-break: keep-all` — Korean words stay whole and break at spaces (like a Korean page),
    /// instead of between any two syllables. A word longer than the line still breaks (the emergency wrap).
    pub(crate) fn break_indices(text: &str) -> impl Iterator<Item = usize> {
        let mut options = icu_segmenter::options::LineBreakOptions::default();
        options.word_option = Some(icu_segmenter::options::LineBreakWordOption::KeepAll);
        icu_segmenter::LineSegmenter::new_for_non_complex_scripts(options).segment_str(text)
    }"""
assert s.count(old) == 1, "gpui line_wrapper.rs changed: update get-gpui.sh"
open(p, "w", encoding="utf-8").write(s.replace(old, new))
PY
rm -rf vendor/gpui && mv vendor/gpui.new vendor/gpui
