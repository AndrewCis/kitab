# SPDX-License-Identifier: AGPL-3.0-or-later
"""Make the patched copy of gpui 0.2.2 the workspace builds against (ADR 0002).

Copies gpui-0.2.2 from the local cargo registry into vendor/gpui-0.2.2 (git-ignored;
the workspace Cargo.toml points `[patch.crates-io] gpui` at it) and applies Kitab's
Windows patches, measured in docs/perf/baseline.md. They are ON by default; each has
an environment switch to turn it off so it can still be benchmarked:

  Fonts   DirectWrite skips re-checking every system font file at start-up
          (GetSystemFontCollection checkForUpdates = false). The not-found fallback still
          checks, so fonts installed later load. Off: KITAB_GPUI_FONT_UPDATE_CHECK=1.
          Source: stofu5678/ume_editor#23.
  Adapter No throwaway probe device per adapter. KITAB_GPU=low-power|high-performance|warp
          picks by preference (warp = software Direct3D); default is the first adapter.
  Lean    2 swap-chain buffers instead of 3. Off: KITAB_GPUI_FULL=1. (Paths kept
          their 4x MSAA from 1.5.2: single-sampled, pen ink was jagged, #31.)
  Heap    The manifest enables the Windows segment heap.
  Fallback When Direct3D 11 fails on the chosen adapter, every other one is tried,
          then WARP (software). KITAB_GPU=test-fallback goes straight to WARP.
  Frames  Windows are woken by the vsync thread only when something changed or
          an animation waits for a frame (idle CPU 0 %). KITAB_GPUI_FULL has no say.
  Scale   An interface size factor (Settings › Appearance) multiplies every
          window's scale; gpui::kitab_set_ui_scale sets it.
  Display A window reopened on a monitor with a different scale is placed with
          that monitor's scale.
  Select  TextLayout::kitab_bounds: bounds without the panic, for hit-testing.
  RTL     Right-to-left glyph runs (Arabic, Hebrew) are placed at DirectWrite's
          origin and advance leftwards, instead of left to right.
  Paths   The two window-sized textures paths are drawn through are 1x1 until
          a frame has a path to draw (ink, a drawn shape), and go back after 30
          frames without one. With 4x MSAA they are 20 bytes per window pixel
          (72 MB in a 2400x1500 window), paid only while ink or a shape that
          isn't saved yet is on screen; saved marks are drawn by MuPDF.
  Touch   Windows touch screens and pens. A finger pans (WM_GESTURE GID_PAN, with
          inertia) as fine scroll steps; a pinch (GID_ZOOM) arrives as a scroll
          with Ctrl held whose y is 200 x ln(ratio), which the app reads as a
          zoom factor. Pen input (WM_POINTER* with PT_PEN) is dispatched as
          mouse events so Windows Ink pens draw and click instead of panning.
          A wheel message's own Ctrl and Shift flags decide (a touchpad pinch says
          Ctrl; a key let go in another window can't leave Kitab zooming).
  X11Max  Linux X11: a window opened maximised sets _NET_WM_STATE itself before
          it's mapped (the message gpui sent was ignored), so Kitab reopens
          maximised.
  Atlas   Linux: a texture freed before the frame that would fill it (a tab
          closed just after its pages were drawn) takes its queued upload and
          start-up with it. The frame looked the texture up afterwards and
          panicked, which took Kitab down (GitHub #19).
  Wayland A Wayland compositor without what gpui needs (xdg_wm_base 2+,
          wl_compositor 3+, wl_shm, wl_seat; WSLg's is too old) is passed over
          for X11 when there's a DISPLAY, instead of panicking at start-up.
  MenuKey macOS's menu bar shows a command's key only when it has Ctrl or Cmd
          in it. A key equivalent there is live: with a plain one (N for the
          next page) the menu could take the letter while it is being typed.
  Align   Centred and right-aligned text is hit-tested where it's drawn
          (TextLayout::index_for_position undoes each row's shift).
  Batches Letters are sorted by the texture they're on, not by a tile number that
          repeats across textures: with many documents opened there are several
          textures, and nearly every letter became a draw call of its own.
  Pixels  RenderImage::kitab_husk: an image that is only on the GPU. Once a page
          has been uploaded its pixels in RAM are let go and a husk (same id and
          size, no bytes) stands in for it. Painting a husk whose texture is
          gone (device lost) paints nothing and counts in gpui::kitab_image_misses,
          so the app renders the page again.
  Hands   Windows: CursorStyle::OpenHand and ClosedHand (the hand tool, dragging
          a page or a row) were the arrow, Windows having no grab cursors.
          They are the system's hand now.
  Taskbar Windows: a maximised window with the taskbar set to hide itself
          filled the screen less one row of pixels at the taskbar's edge, so
          the taskbar could still slide in, and the desktop showed through
          that row (GitHub #28). The window now says it's no full-screen app
          (the NonRudeHWND property) and fills the whole screen.
  Bitmap  Windows: a copied image goes on the clipboard as a bitmap (CF_DIB)
          as well as "PNG", so apps that paste only bitmaps (Paint, Teams,
          Office) get it; with "PNG" alone a diagram's Copy image pasted nothing.
  Animate An element whose animation chain got shorter under the same id (an
          entrance with a delay, then without) resumed at a step it no longer
          had, and the index panicked, which took Kitab down (GitHub #77). It
          goes on at its last step instead.
  Prompt  Linux without a native dialog: a long detail line ran out of GPUI's
          own prompt and was cut off, so the recovery prompt didn't name all
          the files (GitHub #180). It wraps now.
  Comics  MuPDF's comic reader (ZIP and TAR) added up a run of digits in an
          int, so timestamp names came out of order (GitHub #135), and counted
          Finder's `__MACOSX/` and `._` files as pages, which drew blank
          (GitHub #175).
  Rigid   Text shook while a list scrolled: each line of text is drawn at a
          whole pixel, rounded on its own, so when the list had moved by part
          of a pixel some lines stepped a frame before their neighbours. A
          list now draws its items at whole screen pixels: a Markdown page
          moves as one piece, as a PDF page (one picture) always did.

Run `python tools/patch_gpui.py` once after cloning (and after a gpui version bump).

gpui is Apache-2.0; its LICENSE files travel with the copy.
Run: python patch_gpui.py   (then cargo build --release in this folder)
"""
import glob
import os
import pathlib
import shutil
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
DEST = ROOT / "vendor" / "gpui-0.2.2"


# SHA-256 of gpui-0.2.2.crate from crates.io (the file the workspace has
# always been built from). Cargo.lock has none: gpui is patched to a path.
GPUI_SHA256 = "979b45cfa6ec723b6f42330915a1b3769b930d02b2d505f9697f8ca602bee707"


def download_copy() -> pathlib.Path:
    """gpui-0.2.2 straight from crates.io, checked against GPUI_SHA256: a fresh
    clone (CI) can't `cargo fetch` while [patch] points at a missing folder."""
    import hashlib
    import tarfile
    import tempfile
    import urllib.request

    url = "https://static.crates.io/crates/gpui/gpui-0.2.2.crate"
    data = urllib.request.urlopen(url, timeout=120).read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != GPUI_SHA256:
        sys.exit(f"gpui-0.2.2.crate has SHA-256 {digest}, expected {GPUI_SHA256}")
    out = pathlib.Path(tempfile.mkdtemp(prefix="kitab-gpui-"))
    crate = out / "gpui-0.2.2.crate"
    crate.write_bytes(data)
    with tarfile.open(crate, "r:gz") as tar:
        tar.extractall(out, filter="data")
    return out / "gpui-0.2.2"


def registry_copy() -> pathlib.Path:
    home = pathlib.Path(os.environ.get("CARGO_HOME", pathlib.Path.home() / ".cargo"))
    hits = glob.glob(str(home / "registry" / "src" / "*" / "gpui-0.2.2"))
    if not hits:
        print("gpui-0.2.2 isn't in the cargo registry; downloading it from crates.io")
        return download_copy()
    return pathlib.Path(hits[0])


def edit(rel: str, pairs: list[tuple[str, str]]) -> None:
    p = DEST / rel
    s = p.read_text(encoding="utf8")
    for old, new in pairs:
        if old not in s:
            sys.exit(f"{rel}: patch anchor not found (gpui changed?): {old[:80]!r}")
        s = s.replace(old, new, 1)
    p.write_text(s, encoding="utf8")


def main() -> None:
    src = registry_copy()
    if DEST.exists():
        shutil.rmtree(DEST)
    shutil.copytree(src, DEST, ignore=shutil.ignore_patterns("examples", "docs", "tests", ".cargo-ok"))

    # 1. Fonts: the start-up system font collection skips the per-file update check.
    edit("src/platform/windows/direct_write.rs", [(
        """                .GetSystemFontCollection(false, &mut result, true)?;""",
        """                // Kitab patch (ADR 0002): checkForUpdates = true re-reads every system
                // font file on each launch. The not-found fallback below still checks.
                .GetSystemFontCollection(
                    false,
                    &mut result,
                    std::env::var_os("KITAB_GPUI_FONT_UPDATE_CHECK").is_some(),
                )?;""",
    )])

    # 2. GPU: choose the adapter by preference and skip the probe device.
    edit("src/platform/windows/directx_devices.rs", [(
        """fn get_adapter(dxgi_factory: &IDXGIFactory6, debug_layer_available: bool) -> Result<IDXGIAdapter1> {
    for adapter_index in 0.. {""",
        """fn get_adapter(dxgi_factory: &IDXGIFactory6, debug_layer_available: bool) -> Result<IDXGIAdapter1> {
    // Kitab patch (ADR 0002): ask DXGI for the preferred adapter and don't create a
    // throwaway D3D11 device on it. Creating the first device initialises the driver,
    // which is the slow part; doing it twice doubles the cost.
    if let Ok(pref) = std::env::var("KITAB_GPU") {
        // Software rendering (WARP): no vendor driver in the process. Its memory and
        // CPU cost are measured against the hardware adapters (ADR 0002).
        if pref == "warp" {
            if let Ok(adapter) = unsafe { dxgi_factory.EnumWarpAdapter::<IDXGIAdapter1>() } {
                log::info!("Using GPU: Microsoft Basic Render Driver (WARP)");
                return Ok(adapter);
            }
        }
        use windows::Win32::Graphics::Dxgi::{
            DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE, DXGI_GPU_PREFERENCE_MINIMUM_POWER,
        };
        let preference = if pref == "high-performance" {
            DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE
        } else {
            DXGI_GPU_PREFERENCE_MINIMUM_POWER
        };
        if let Ok(adapter) =
            unsafe { dxgi_factory.EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, preference) }
        {
            if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                let gpu_name = String::from_utf16_lossy(&desc.Description)
                    .trim_matches(char::from(0))
                    .to_string();
                log::info!("Using GPU (by preference {pref}): {}", gpu_name);
            }
            return Ok(adapter);
        }
    }
    // Default: the first adapter, without creating a probe device on it.
    if let Ok(adapter) = unsafe { dxgi_factory.EnumAdapters(0) }.and_then(|a| a.cast::<IDXGIAdapter1>()) {
        return Ok(adapter);
    }
    for adapter_index in 0.. {""",
    )])
    # 3. Lean GPU memory: 2 swap-chain buffers instead of 3. Paths keep gpui's 4x
    #    MSAA: single-sampled, pen ink was jagged (GitHub #31), and the Paths
    #    patch already keeps the path textures 1x1 while nothing draws a path.
    lean_fn = """

/// Kitab patch (ADR 0002): lean mode (default; KITAB_GPUI_FULL=1 turns it off) trades one
/// back buffer for less GPU memory.
fn kitab_lean() -> bool {
    std::env::var_os("KITAB_GPUI_FULL").is_none()
}

fn kitab_buffer_count() -> u32 {
    if kitab_lean() { 2 } else { BUFFER_COUNT as u32 }
}
"""
    p = DEST / "src/platform/windows/directx_renderer.rs"
    s = p.read_text(encoding="utf8")
    if s.count("BUFFER_COUNT as u32") != 3:
        sys.exit("directx_renderer.rs: expected 3 uses of BUFFER_COUNT as u32")
    s = s.replace("BUFFER_COUNT as u32", "kitab_buffer_count()")
    p.write_text(s + lean_fn, encoding="utf8")
    # 4. Segment heap (Windows 10 2004+): the process heap (Rust's System allocator)
    #    commits less and fragments less. zed#54538 measured 124 -> 91 MB.
    edit("resources/windows/gpui.manifest.xml", [(
        """            <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>""",
        """            <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
            <heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>""",
    )])
    # 5. Right-to-left text: DirectWrite shapes Arabic and Hebrew and runs the
    #    bidi algorithm, then hands each glyph run with its origin and bidi
    #    level. gpui ignored both and laid every run left to right after the
    #    previous one, so RTL words came out backwards. Place each run at its
    #    origin; odd-level runs advance leftwards.
    edit("src/platform/windows/direct_write.rs", [
        ("""        _baselineoriginx: f32,
        _baselineoriginy: f32,
        _measuringmode: DWRITE_MEASURING_MODE,
        glyphrun: *const DWRITE_GLYPH_RUN,""",
         """        baselineoriginx: f32,
        _baselineoriginy: f32,
        _measuringmode: DWRITE_MEASURING_MODE,
        glyphrun: *const DWRITE_GLYPH_RUN,"""),
        ("""        let mut cluster_analyzer = ClusterAnalyzer::new(cluster_map, glyph_count);""",
         """        // Kitab: runs sit at DirectWrite's origin; RTL runs advance leftwards.
        let rtl = glyphrun.bidiLevel % 2 == 1;
        let mut pen = baselineoriginx;
        let mut cluster_analyzer = ClusterAnalyzer::new(cluster_map, glyph_count);"""),
        ("""                let this_glyph_idx = glyph_idx + cluster_glyph_idx;
                glyphs.push(ShapedGlyph {
                    id,
                    position: point(
                        px(context.width + glyph_offsets[this_glyph_idx].advanceOffset),
                        px(0.0),
                    ),""",
         """                let this_glyph_idx = glyph_idx + cluster_glyph_idx;
                let advance = glyph_advances[this_glyph_idx];
                let offset = glyph_offsets[this_glyph_idx].advanceOffset;
                let x = if rtl { pen - advance - offset } else { pen + offset };
                pen = if rtl { pen - advance } else { pen + advance };
                glyphs.push(ShapedGlyph {
                    id,
                    position: point(px(x), px(0.0)),"""),
        ("""                context.width += glyph_advances[this_glyph_idx];
            }""",
         """            }"""),
    ])
    # The line's width is the right edge of the rightmost run so far (runs come
    # in visual order).
    edit("src/platform/windows/direct_write.rs", [
        ("""            glyph_idx += cluster_glyph_count;
        }""",
         """            glyph_idx += cluster_glyph_count;
        }
        context.width = context.width.max(if rtl { baselineoriginx } else { pen });"""),
    ])
    # 6. The title bar: dragging the window, and its minimise, maximise and
    #    close buttons. gpui sends a press there through the app first and,
    #    when something prevented the default, swallows it. Any focusable
    #    ancestor does that (click-to-focus calls prevent_default), so a drag
    #    never reached Windows and the buttons never recorded their press.
    #    The app still sees the press; Windows always gets it on these areas.
    edit("src/platform/windows/events.rs", [
        ("""            let result = func(input);
            let handled = !result.propagate || result.default_prevented;
            self.state.borrow_mut().callbacks.input = Some(func);

            if handled {
                return Some(0);
            }
        } else {
            drop(lock);
        };

        // Since these are handled in handle_nc_mouse_up_msg we must prevent the default window proc""",
         """            let result = func(input);
            let handled = !result.propagate || result.default_prevented;
            self.state.borrow_mut().callbacks.input = Some(func);

            let caption = matches!(
                wparam.0 as u32,
                HTCAPTION | HTMINBUTTON | HTMAXBUTTON | HTCLOSE
            );
            if handled && !caption {
                return Some(0);
            }
        } else {
            drop(lock);
        };

        // Since these are handled in handle_nc_mouse_up_msg we must prevent the default window proc"""),
    ])
    # 7. A GPU that can't run gpui: when Direct3D 11 can't be created on the
    #    chosen adapter (an old GPU, a broken driver, some virtual machines and
    #    remote sessions), try every other adapter, then WARP (software
    #    Direct3D, part of Windows) instead of failing to open a window.
    #    KITAB_GPU=test-fallback skips the hardware adapters, to test this.
    edit("src/platform/windows/directx_devices.rs", [
        ("""        let adapter =
            get_adapter(&dxgi_factory, debug_layer_available).context("Getting DXGI adapter")?;
        let (device, device_context) = {
            let mut context: Option<ID3D11DeviceContext> = None;
            let mut feature_level = D3D_FEATURE_LEVEL::default();
            let device = get_device(
                &adapter,
                Some(&mut context),
                Some(&mut feature_level),
                debug_layer_available,
            )
            .context("Creating Direct3D device")?;
            match feature_level {""",
         """        let first = get_adapter(&dxgi_factory, debug_layer_available)
            .context("Getting DXGI adapter")
            .log_err();
        let (adapter, device, context, feature_level) =
            kitab_open_device(&dxgi_factory, first, debug_layer_available)?;
        let (device, device_context) = {
            match feature_level {"""),
        ("""            (device, context.unwrap())
        };""",
         """            (device, context)
        };"""),
        ("""#[inline]
fn check_debug_layer_available() -> bool {""",
         """/// Kitab patch: Direct3D 11 on the first adapter that can run it: the chosen
/// one, then every other adapter, then WARP (software, always present).
fn kitab_open_device(
    factory: &IDXGIFactory6,
    first: Option<IDXGIAdapter1>,
    debug_layer_available: bool,
) -> Result<(IDXGIAdapter1, ID3D11Device, ID3D11DeviceContext, D3D_FEATURE_LEVEL)> {
    let skip_hardware = std::env::var("KITAB_GPU").is_ok_and(|v| v == "test-fallback");
    // Adapters are told apart by LUID: each enumeration returns new objects.
    let mut tried: Vec<(u32, i32)> = Vec::new();
    let mut candidates: Vec<IDXGIAdapter1> = Vec::new();
    if !skip_hardware {
        candidates.extend(first);
        for i in 0..16 {
            match unsafe { factory.EnumAdapters(i) }.and_then(|a| a.cast::<IDXGIAdapter1>()) {
                Ok(a) => candidates.push(a),
                Err(_) => break,
            }
        }
    }
    if let Ok(warp) = unsafe { factory.EnumWarpAdapter::<IDXGIAdapter1>() } {
        candidates.push(warp);
    }
    let mut last = anyhow::anyhow!("No graphics adapter");
    for adapter in candidates {
        let desc = unsafe { adapter.GetDesc1() }.unwrap_or_default();
        let luid = (desc.AdapterLuid.LowPart, desc.AdapterLuid.HighPart);
        if tried.contains(&luid) {
            continue;
        }
        tried.push(luid);
        let name = String::from_utf16_lossy(&desc.Description)
            .trim_matches(char::from(0))
            .to_string();
        let mut context: Option<ID3D11DeviceContext> = None;
        let mut feature_level = D3D_FEATURE_LEVEL::default();
        match get_device(
            &adapter,
            Some(&mut context),
            Some(&mut feature_level),
            debug_layer_available,
        ) {
            Ok(device) => {
                if let Some(context) = context {
                    if tried.len() > 1 {
                        log::warn!("Using GPU {name} after the first one failed");
                    }
                    return Ok((adapter, device, context, feature_level));
                }
            }
            Err(e) => {
                log::warn!("Direct3D 11 failed on {name}: {e:#}");
                last = e;
            }
        }
    }
    Err(last.context("Creating Direct3D device"))
}

#[inline]
fn check_debug_layer_available() -> bool {"""),
    ])
    # 8. A window reopened on another monitor: the saved bounds are in that
    #    monitor's logical pixels, and the check for which monitor they're
    #    on uses its scale; place the window with that scale too, not the
    #    primary monitor's, or it lands elsewhere when the two differ.
    edit("src/platform/windows/window.rs", [
        ("""    let bounds = bounds.to_device_pixels(scale_factor);
    placement.rcNormalPosition = calculate_window_rect(bounds, border_offset);""",
         """    // Kitab patch: the display's own scale (it's where the window goes).
    let _ = scale_factor;
    let bounds = bounds.to_device_pixels(display.scale_factor);
    placement.rcNormalPosition = calculate_window_rect(bounds, border_offset);"""),
    ])
    edit("src/platform/windows/display.rs", [
        ("""    pub display_id: DisplayId,
    scale_factor: f32,""", """    pub display_id: DisplayId,
    pub(crate) scale_factor: f32,"""),
    ])
    # 9. Frames on demand: the vsync thread woke every window on every display
    #    refresh (60-144 times a second), costing about 2 % of a core while
    #    nothing changed. A window that changed, or waits for a frame
    #    callback (animations), raises a flag; the vsync thread wakes windows
    #    only while it's up, and rests in between. GPUI's one second of
    #    presents after input (it keeps the display's refresh rate up) keeps
    #    the flag up. Same idea as zed#63182.
    edit("src/window.rs", [
        ("""struct WindowInvalidatorInner {""",
         """/// Kitab patch: a window changed or waits for a frame; the vsync thread
/// wakes windows only while this is set.
pub(crate) static KITAB_FRAME_WANTED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(true);
/// The vsync thread, woken when a frame is wanted while it rests.
pub(crate) static KITAB_VSYNC_THREAD: std::sync::OnceLock<std::thread::Thread> =
    std::sync::OnceLock::new();

/// Kitab patch: ask the vsync thread for a frame.
pub(crate) fn kitab_want_frame() {
    if !KITAB_FRAME_WANTED.swap(true, std::sync::atomic::Ordering::AcqRel) {
        if let Some(t) = KITAB_VSYNC_THREAD.get() {
            t.unpark();
        }
    }
}

struct WindowInvalidatorInner {"""),
        ("""        if inner.draw_phase == DrawPhase::None {
            inner.dirty = true;
            cx.push_effect(Effect::Notify { emitter: entity });""",
         """        if inner.draw_phase == DrawPhase::None {
            inner.dirty = true;
            kitab_want_frame();
            cx.push_effect(Effect::Notify { emitter: entity });"""),
        ("""    pub fn set_dirty(&self, dirty: bool) {
        self.inner.borrow_mut().dirty = dirty
    }""",
         """    pub fn set_dirty(&self, dirty: bool) {
        if dirty {
            kitab_want_frame();
        }
        self.inner.borrow_mut().dirty = dirty
    }"""),
        ("""    pub fn on_next_frame(&self, callback: impl FnOnce(&mut Window, &mut App) + 'static) {
        RefCell::borrow_mut(&self.next_frame_callbacks).push(Box::new(callback));""",
         """    pub fn on_next_frame(&self, callback: impl FnOnce(&mut Window, &mut App) + 'static) {
        kitab_want_frame();
        RefCell::borrow_mut(&self.next_frame_callbacks).push(Box::new(callback));"""),
        ("""                let needs_present = request_frame_options.require_presentation
                    || needs_present.get()
                    || (active.get()
                        && last_input_timestamp.get().elapsed() < Duration::from_secs(1));""",
         """                let needs_present = request_frame_options.require_presentation
                    || needs_present.get()
                    || (active.get()
                        && last_input_timestamp.get().elapsed() < Duration::from_secs(1));
                // Kitab patch: presents still to come need frames too.
                if needs_present {
                    kitab_want_frame();
                }"""),
    ])
    edit("src/platform/windows/platform.rs", [
        ("""                let vsync_provider = VSyncProvider::new();
                loop {
                    vsync_provider.wait_for_vsync();""",
         """                let vsync_provider = VSyncProvider::new();
                let _ = crate::window::KITAB_VSYNC_THREAD.set(std::thread::current());
                loop {
                    // Kitab patch: rest until a frame is wanted (and check the
                    // device a few times a second meanwhile).
                    if !crate::window::KITAB_FRAME_WANTED.load(std::sync::atomic::Ordering::Acquire) {
                        std::thread::park_timeout(std::time::Duration::from_millis(250));
                    }
                    vsync_provider.wait_for_vsync();"""),
        ("""                    for hwnd in all_windows.read().iter() {
                        unsafe {
                            let _ = RedrawWindow(Some(hwnd.as_raw()), None, None, RDW_INVALIDATE);
                        }
                    }""",
         """                    if !crate::window::KITAB_FRAME_WANTED
                        .swap(false, std::sync::atomic::Ordering::AcqRel)
                    {
                        continue;
                    }
                    for hwnd in all_windows.read().iter() {
                        unsafe {
                            let _ = RedrawWindow(Some(hwnd.as_raw()), None, None, RDW_INVALIDATE);
                        }
                    }"""),
    ])
    #    The window is marked painted before its frame is drawn, not after: a
    #    repaint the vsync thread asks for while a slow frame is drawing (the
    #    next step of an animation) was wiped out by the late ValidateRect,
    #    and with the flag already spent nothing drew again until the mouse
    #    moved: dialogs stuck half faded in.
    edit("src/platform/windows/events.rs", [
        ("""        let mut request_frame = self.state.borrow_mut().callbacks.request_frame.take()?;
        request_frame(RequestFrameOptions {
            require_presentation: false,
            force_render,
        });
        self.state.borrow_mut().callbacks.request_frame = Some(request_frame);
        unsafe { ValidateRect(Some(handle), None).ok().log_err() };
        Some(0)""",
         """        let mut request_frame = self.state.borrow_mut().callbacks.request_frame.take()?;
        // Kitab patch: painted first, so a repaint asked for meanwhile stands.
        unsafe { ValidateRect(Some(handle), None).ok().log_err() };
        request_frame(RequestFrameOptions {
            require_presentation: false,
            force_render,
        });
        self.state.borrow_mut().callbacks.request_frame = Some(request_frame);
        Some(0)"""),
    ])
    #    Paths can be moved: a stroke (a pen mark) is tessellated once at
    #    the page's corner and placed where the page is each frame, instead
    #    of being tessellated again on every frame of a scroll.
    edit("src/scene.rs", [
        ("""    /// Scale this path by the given factor.
    pub fn scale(&self, factor: f32) -> Path<ScaledPixels> {""",
         """    /// Kitab patch: this path moved by `by` (moving vertices costs far
    /// less than tessellating the stroke again).
    pub fn kitab_offset(&self, by: Point<Pixels>) -> Path<Pixels> {
        let mut p = self.clone();
        p.bounds.origin = p.bounds.origin + by;
        p.start = p.start + by;
        p.current = p.current + by;
        for v in &mut p.vertices {
            v.xy_position = v.xy_position + by;
        }
        p
    }

    /// Scale this path by the given factor.
    pub fn scale(&self, factor: f32) -> Path<ScaledPixels> {"""),
    ])
    #    And a frame that ends still wanting another (a notify that came in
    #    while it drew, an animation's next step) asks for it again.
    edit("src/window.rs", [
        ("""            let last_input_timestamp = last_input_timestamp.clone();
            move |request_frame_options| {""",
         """            let last_input_timestamp = last_input_timestamp.clone();
            let kitab_callbacks = next_frame_callbacks.clone();
            move |request_frame_options| {"""),
        ("""                handle
                    .update(&mut cx, |_, window, _| {
                        window.complete_frame();
                    })
                    .log_err();
            }
        }));""",
         """                handle
                    .update(&mut cx, |_, window, _| {
                        window.complete_frame();
                    })
                    .log_err();
                // Kitab patch: more to draw already: ask for the next frame.
                if invalidator.is_dirty() || !kitab_callbacks.borrow().is_empty() {
                    kitab_want_frame();
                }
            }
        }));"""),
    ])
    # 10. Interface size (Kitab's Settings › Appearance): every window's scale
    #     is the monitor's times the user's factor, like a browser's zoom, so
    #     text, icons, spacing and pages all grow together. A DPI message with
    #     the window's own DPI and rectangle applies a new factor at once; the
    #     handler now always lays the window out again (a same-size
    #     SetWindowPos sends no WM_SIZE).
    edit("src/window.rs", [
        ("""struct WindowInvalidatorInner {""",
         """/// Kitab patch: the interface size the user chose (1.0 = the system's),
/// as f32 bits. Windows multiplies every window's scale by it.
static KITAB_UI_SCALE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(0x3f80_0000);

/// Kitab patch: set the interface size (0.5 to 3.0 times the system's).
/// New windows use it; existing ones on their next DPI message.
pub fn kitab_set_ui_scale(scale: f32) {
    let scale = if scale.is_finite() { scale.clamp(0.5, 3.0) } else { 1.0 };
    KITAB_UI_SCALE.store(scale.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// Kitab patch: the interface size factor.
pub fn kitab_ui_scale() -> f32 {
    f32::from_bits(KITAB_UI_SCALE.load(std::sync::atomic::Ordering::Relaxed))
}

struct WindowInvalidatorInner {"""),
    ])
    edit("src/platform/windows/window.rs", [
        ("""            let monitor_dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
            monitor_dpi / USER_DEFAULT_SCREEN_DPI as f32
        };""",
         """            let monitor_dpi = unsafe { GetDpiForWindow(hwnd) } as f32;
            // Kitab patch: times the interface size.
            monitor_dpi / USER_DEFAULT_SCREEN_DPI as f32 * crate::kitab_ui_scale()
        };"""),
    ])
    edit("src/platform/windows/events.rs", [
        ("""        let new_scale_factor = new_dpi / USER_DEFAULT_SCREEN_DPI as f32;""",
         """        // Kitab patch: times the interface size.
        let new_scale_factor = new_dpi / USER_DEFAULT_SCREEN_DPI as f32 * crate::kitab_ui_scale();"""),
        ("""        // When maximized, SetWindowPos doesn't send WM_SIZE, so we need to manually
        // update the size and call the resize callback
        if is_maximized {
            let device_size = size(DevicePixels(width), DevicePixels(height));
            self.handle_size_change(device_size, new_scale_factor, true);
        }""",
         """        // When maximized, SetWindowPos doesn't send WM_SIZE, so we need to manually
        // update the size and call the resize callback. Kitab patch: nor does
        // a move to the same rectangle (a new interface size), so always.
        // The client area as it ended up (a minimum size may have grown it).
        let _ = (is_maximized, width, height);
        let mut client = RECT::default();
        unsafe { GetClientRect(handle, &mut client) }.log_err();
        let device_size = size(
            DevicePixels(client.right - client.left),
            DevicePixels(client.bottom - client.top),
        );
        self.handle_size_change(device_size, new_scale_factor, true);"""),
        ("""        let min_size = lock.min_size?;
        let scale_factor = lock.scale_factor;""",
         """        let min_size = lock.min_size?;
        // Kitab patch: the smallest window is set in screen terms, not grown
        // with the interface size (at 200 % it wouldn't fit the screen).
        let scale_factor = lock.scale_factor / crate::kitab_ui_scale();"""),
    ])
    # Displays measure in the same scaled points as windows, so positions,
    # sizes and "which monitor is this on" agree at any interface size.
    edit("src/platform/windows/display.rs", [
        ("""    Ok(dpi_x as f32 / USER_DEFAULT_SCREEN_DPI as f32)
}""",
         """    // Kitab patch: times the interface size, like every window's scale.
    Ok(dpi_x as f32 / USER_DEFAULT_SCREEN_DPI as f32 * crate::kitab_ui_scale())
}"""),
    ])
    # 11. Text selection in Kitab's Markdown view hit-tests laid-out text; the
    #     stock accessors panic before layout, so a checked one.
    edit("src/elements/text.rs", [
        ("""    /// The bounds of this layout.
    pub fn bounds(&self) -> Bounds<Pixels> {""",
         """    /// Kitab patch: the bounds once laid out and painted, else `None`.
    pub fn kitab_bounds(&self) -> Option<Bounds<Pixels>> {
        self.0.borrow().as_ref().and_then(|s| s.bounds)
    }

    /// The bounds of this layout.
    pub fn bounds(&self) -> Bounds<Pixels> {"""),
    ])
    husk_patch()
    path_patch()
    touch_patch()
    blade_atlas_pending_fix()
    wayland_fallback_patch()
    menu_key_patch()
    aligned_hit_test_patch()
    zed_backports()
    hand_cursor_patch()
    taskbar_patch()
    image_pixel_patch()
    clipboard_bitmap_patch()
    x11_maximize_patch()
    animation_step_patch()
    list_heights_patch()
    whole_pixel_scroll_patch()
    display_gone_patch()
    mac_pinch_patch()
    password_store_patch()
    prompt_wrap_patch()
    ellipsis_patch()
    print(f"patched gpui copy: {DEST}")
    xim_ctext_fix()
    mupdf_sys_arm64()
    mupdf_locked_pdfs()
    mupdf_shared_store()
    mupdf_image_mask_alpha()
    mupdf_book_style()
    mupdf_combo_labels()
    mupdf_list_highlights()
    mupdf_soft_hyphen()
    mupdf_epub_hash_names()
    mupdf_link_margins()
    mupdf_comic_pages()


def password_store_patch() -> None:
    """The system's password store (GitHub #222): entries are named after
    Kitab, not Zed, and tests get a store of their own in memory."""
    edit("src/platform/windows/util.rs", [
        ('format!("zed:url={}", url)', 'format!("Kitab Reader: {}", url)'),
    ])
    edit("src/platform/linux/platform.rs", [
        ('KEYRING_LABEL: &str = "zed-github-account"', 'KEYRING_LABEL: &str = "Kitab Reader"'),
    ])
    edit("src/platform/test/platform.rs", [
        ("""    fn write_credentials(&self, _url: &str, _username: &str, _password: &[u8]) -> Task<Result<()>> {
        Task::ready(Ok(()))""",
         """    fn write_credentials(&self, url: &str, username: &str, password: &[u8]) -> Task<Result<()>> {
        let entry = (username.to_string(), password.to_vec());
        KITAB_CREDENTIALS.with(|c| c.borrow_mut().insert(url.to_string(), entry));
        Task::ready(Ok(()))"""),
        ("""    fn read_credentials(&self, _url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(None))""",
         """    fn read_credentials(&self, url: &str) -> Task<Result<Option<(String, Vec<u8>)>>> {
        Task::ready(Ok(KITAB_CREDENTIALS.with(|c| c.borrow().get(url).cloned())))"""),
        ("""    fn delete_credentials(&self, _url: &str) -> Task<Result<()>> {
""",
         """    fn delete_credentials(&self, url: &str) -> Task<Result<()>> {
        KITAB_CREDENTIALS.with(|c| c.borrow_mut().remove(url));
"""),
        ("""/// TestPlatform implements the Platform trait for use in tests.
""",
         """thread_local! {
    /// Kitab patch: each test's password store.
    static KITAB_CREDENTIALS: std::cell::RefCell<
        std::collections::HashMap<String, (String, Vec<u8>)>,
    > = Default::default();
}

/// TestPlatform implements the Platform trait for use in tests.
"""),
    ])


def ellipsis_patch() -> None:
    """A label too long for its place ends in "…" (`text_ellipsis`). GPUI
    measures it whole first and kept that, so the end was just clipped."""
    edit("src/elements/text.rs", [
        ("""                if let Some(text_layout) = element_state.0.borrow().as_ref()
                    && text_layout.size.is_some()
                    && (wrap_width.is_none() || wrap_width == text_layout.wrap_width)
                {
                    return text_layout.size.unwrap();
                }
""",
         """                // Kitab patch: a line first measured whole is cut when it's
                // then given less room (the whole one was kept, clipped and
                // with no "…").
                if let Some(text_layout) = element_state.0.borrow().as_ref()
                    && text_layout.size.is_some()
                    && (wrap_width.is_none() || wrap_width == text_layout.wrap_width)
                    && (wrap_width.is_some()
                        || truncate_width.is_none()
                        || truncate_width == text_layout.kitab_truncate)
                {
                    return text_layout.size.unwrap();
                }
                let kitab_truncate = truncate_width;
                // Kitab patch: only when it's too long as drawn: adding up
                // its characters, as `truncate_line` does, comes out wider
                // than a kerned line, which cut text that fits.
                let truncate_width = truncate_width.filter(|room| {
                    wrap_width.is_some()
                        || window
                            .text_system()
                            .shape_text(text.clone(), font_size, &runs, None, None)
                            .map_or(true, |lines| {
                                lines.iter().any(|l| l.width().ceil() > room.ceil())
                            })
                });
                let mut runs = runs.clone();
"""),
        ("""                        wrap_width,
                        size: Some(Size::default()),""",
         """                        wrap_width,
                        kitab_truncate,
                        size: Some(Size::default()),"""),
        ("""                    wrap_width,
                    size: Some(size),""",
         """                    wrap_width,
                    kitab_truncate,
                    size: Some(size),"""),
        ("""        let mut runs = if let Some(runs) = runs {""",
         """        let runs = if let Some(runs) = runs {"""),
        ("""    wrap_width: Option<Pixels>,
    size: Option<Size<Pixels>>,""",
         """    wrap_width: Option<Pixels>,
    /// Kitab patch: the room a single line was cut to.
    kitab_truncate: Option<Pixels>,
    size: Option<Size<Pixels>>,"""),
    ])


def list_heights_patch() -> None:
    """List: each item's measured height, so a scroll bar can estimate the rest.

    GPUI counts an item it hasn't measured yet as 0 px tall, so a Markdown
    document's scroll bar grew shorter (and its place jumped) as blocks came
    into view and got measured."""
    edit("src/elements/list.rs", [
        ("""    /// Return the bounds of the viewport in pixels.
    pub fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().last_layout_bounds.unwrap_or_default()
    }
""",
         """    /// Return the bounds of the viewport in pixels.
    pub fn viewport_bounds(&self) -> Bounds<Pixels> {
        self.0.borrow().last_layout_bounds.unwrap_or_default()
    }

    /// Kitab patch: every item's height as last measured, `None` for one
    /// not measured yet (not near the view since the list or its width
    /// changed).
    pub fn kitab_item_heights(&self) -> Vec<Option<Pixels>> {
        self.0
            .borrow()
            .items
            .iter()
            .map(|item| item.size().map(|s| s.height))
            .collect()
    }
"""),
    ])


def whole_pixel_scroll_patch() -> None:
    """Lists scroll by whole screen pixels, so text moves as one piece.

    `paint_glyph` floors each glyph to a whole pixel. Lines sit at different
    fractions of one (at 150 %, every other line of an odd line height is
    half a pixel off), so a list scrolled by part of a pixel moved some lines
    a frame before others: they wobbled a pixel against each other all
    through a glide. Layout already rounds item heights to whole screen
    pixels, so rounding where the first item goes keeps every line's fraction
    the same from frame to frame. Only the drawing is rounded: the scroll
    offset keeps its fraction, so slow scrolling still adds up.

    Positions divided by the scale and multiplied back come out a hair either
    side of the whole number, which floored to two different pixels. The
    floors get a 64th of a pixel of room (`kitab_floor`)."""
    edit("src/elements/list.rs", [
        ("""                item_origin.y -= layout_response.scroll_top.offset_in_item;
""",
         """                item_origin.y -= layout_response.scroll_top.offset_in_item;
                // Kitab patch: at a whole screen pixel, so every line of text
                // moves in the same frame.
                let scale = window.scale_factor();
                item_origin.y = px((item_origin.y.0 * scale).round() / scale);
"""),
    ])
    edit("src/geometry.rs", [
        ("""    /// Rounds the `ScaledPixels` value to the nearest whole number.
""",
         """    /// Kitab patch: floor, with room for rounding error: a position a hair
    /// under a whole pixel is that pixel, not the one before.
    pub(crate) fn kitab_floor(&self) -> Self {
        Self((self.0 + 1.0 / 64.0).floor())
    }

    /// Rounds the `ScaledPixels` value to the nearest whole number.
"""),
    ])
    glyph = ("origin: glyph_origin.map(|px| px.floor()) + raster_bounds.origin.map(Into::into),",
             "origin: point(glyph_origin.x.floor(), glyph_origin.y.kitab_floor())\n"
             "                    + raster_bounds.origin.map(Into::into),")
    edit("src/window.rs", [
        ("""            y: (glyph_origin.y.0.fract() * SUBPIXEL_VARIANTS_Y as f32).floor() as u8,""",
         """            // Kitab patch: with the room `kitab_floor` gives.
            y: ((glyph_origin.y.0 + 1.0 / 64.0).rem_euclid(1.0) * SUBPIXEL_VARIANTS_Y as f32)
                .floor() as u8,"""),
        glyph,  # text
        glyph,  # emoji
        ("origin: bounds.origin.map(|c| c.floor()),",
         "origin: point(bounds.origin.x.floor(), bounds.origin.y.kitab_floor()),"),
    ])


def display_gone_patch() -> None:
    """Windows: a maximized window stays maximized when its monitor goes away
    and comes back (GitHub #93).

    Locking the screen can power a second monitor off, which Windows reports
    as disconnected. GPUI then brought its window back with SW_SHOWNORMAL,
    which also un-maximizes it: a window maximized on that monitor came back
    as a small one every time. SW_RESTORE brings back a minimized window as
    it was (maximized included), and one that isn't minimized is left as is."""
    edit("src/platform/windows/events.rs", [
        ("""        unsafe {
            let _ = ShowWindow(handle, SW_SHOWNORMAL);
        };
        let new_monitor = unsafe { MonitorFromWindow(handle, MONITOR_DEFAULTTONULL) };""",
         """        // Kitab patch (GitHub #93): SW_SHOWNORMAL un-maximized the window.
        unsafe {
            if IsIconic(handle).as_bool() {
                let _ = ShowWindow(handle, SW_RESTORE);
            }
        };
        let new_monitor = unsafe { MonitorFromWindow(handle, MONITOR_DEFAULTTONULL) };"""),
    ])


def mac_pinch_patch() -> None:
    """macOS: a trackpad pinch zooms, as it does on Windows.

    GPUI's view never asked AppKit for magnify events, so a pinch did
    nothing. It now takes them and hands each one on as Windows' pinch is
    (`kitab_send_scroll`): a scroll with Ctrl held, 200 x ln(scale) pixels
    down the page, which the reader turns into zoom about the pointer."""
    edit("src/platform/mac/window.rs", [
        ("""                decl.add_method(
                    sel!(swipeWithEvent:),
                    handle_view_event as extern "C" fn(&Object, Sel, id),
                );""",
         """                decl.add_method(
                    sel!(swipeWithEvent:),
                    handle_view_event as extern "C" fn(&Object, Sel, id),
                );
                // Kitab patch: a trackpad pinch (see events.rs).
                decl.add_method(
                    sel!(magnifyWithEvent:),
                    handle_view_event as extern "C" fn(&Object, Sel, id),
                );"""),
    ])
    edit("src/platform/mac/events.rs", [
        ("""                NSEventType::NSScrollWheel => window_height.map(|window_height| {""",
         """                // Kitab patch: a trackpad pinch, as Windows hands one on: a
                // scroll with Ctrl held, 200 x ln(scale) pixels.
                NSEventType::NSEventTypeMagnify => window_height.map(|window_height| {
                    let phase = match native_event.phase() {
                        NSEventPhase::NSEventPhaseMayBegin | NSEventPhase::NSEventPhaseBegan => {
                            TouchPhase::Started
                        }
                        NSEventPhase::NSEventPhaseEnded => TouchPhase::Ended,
                        _ => TouchPhase::Moved,
                    };
                    let scale = (1.0 + native_event.magnification() as f32).max(0.05);
                    let mut modifiers = read_modifiers(native_event);
                    modifiers.control = true;
                    Self::ScrollWheel(ScrollWheelEvent {
                        position: point(
                            px(native_event.locationInWindow().x as f32),
                            window_height - px(native_event.locationInWindow().y as f32),
                        ),
                        delta: ScrollDelta::Pixels(point(px(0.0), px(scale.ln() * 200.0))),
                        touch_phase: phase,
                        modifiers,
                    })
                }),
                NSEventType::NSScrollWheel => window_height.map(|window_height| {"""),
    ])


def animation_step_patch() -> None:
    """Animate: a chain that got shorter goes on at its last step (GitHub #77)."""
    edit("src/elements/animation.rs", [
        ("""            let animation_ix = state.animation_ix;
""",
         """            // Kitab patch (GitHub #77): the same id came back with fewer
            // animations than it had (a delay dropped): go on at the last one
            // instead of indexing past the end.
            if state.animation_ix >= self.animations.len() {
                state.animation_ix = self.animations.len().saturating_sub(1);
            }
            let animation_ix = state.animation_ix;
"""),
    ])


def x11_maximize_patch() -> None:
    """X11: a window opened maximised (or full screen) is. gpui asks for it with
    a _NET_WM_STATE message before the window is mapped, and window managers
    ignore that for an unmapped window (EWMH: the client sets the property
    itself then), so Kitab reopened at its normal size every time."""
    rel = "src/platform/linux/x11/window.rs"
    edit(rel, [
        ("""    maximized_horizontal: bool,
    hidden: bool,
""",
         """    maximized_horizontal: bool,
    hidden: bool,
    // Kitab patch: mapped yet (until then, state is set as a property).
    kitab_mapped: bool,
"""),
        ("""                maximized_horizontal: false,
                hidden: false,
""",
         """                maximized_horizontal: false,
                hidden: false,
                kitab_mapped: false,
"""),
        ("""    fn zoom(&self) {
        let state = self.0.state.borrow();
        self.set_wm_hints(""",
         """    fn zoom(&self) {
        // Kitab patch: not mapped yet, the window manager ignores the message.
        if self.kitab_preset_state(&[
            self.0.state.borrow().atoms._NET_WM_STATE_MAXIMIZED_VERT,
            self.0.state.borrow().atoms._NET_WM_STATE_MAXIMIZED_HORZ,
        ]) {
            return;
        }
        let state = self.0.state.borrow();
        self.set_wm_hints("""),
        ("""    fn toggle_fullscreen(&self) {
        let state = self.0.state.borrow();
        self.set_wm_hints(""",
         """    fn toggle_fullscreen(&self) {
        // Kitab patch: as zoom.
        if self.kitab_preset_state(&[self.0.state.borrow().atoms._NET_WM_STATE_FULLSCREEN]) {
            return;
        }
        let state = self.0.state.borrow();
        self.set_wm_hints("""),
        ("""    fn map_window(&mut self) -> anyhow::Result<()> {
        check_reply(
            || "X11 MapWindow failed.",
            self.0.xcb.map_window(self.0.x_window),
        )?;
        Ok(())
    }""",
         """    fn map_window(&mut self) -> anyhow::Result<()> {
        check_reply(
            || "X11 MapWindow failed.",
            self.0.xcb.map_window(self.0.x_window),
        )?;
        self.0.state.borrow_mut().kitab_mapped = true;
        Ok(())
    }"""),
        ("""    fn set_wm_hints<C: Display + Send + Sync + 'static, F: FnOnce() -> C>(""",
         """    /// Kitab patch: before the window is mapped, add `atoms` to its
    /// _NET_WM_STATE property (the window manager reads it on mapping).
    /// False once it's mapped: then only a message to the root window works.
    fn kitab_preset_state(&self, atoms: &[u32]) -> bool {
        let state = self.0.state.borrow();
        if state.kitab_mapped {
            return false;
        }
        check_reply(
            || "X11 ChangeProperty32 presetting _NET_WM_STATE failed.",
            self.0.xcb.change_property32(
                xproto::PropMode::APPEND,
                self.0.x_window,
                state.atoms._NET_WM_STATE,
                xproto::AtomEnum::ATOM,
                atoms,
            ),
        )
        .log_err();
        xcb_flush(&self.0.xcb);
        true
    }

    fn set_wm_hints<C: Display + Send + Sync + 'static, F: FnOnce() -> C>("""),
    ])


def hand_cursor_patch() -> None:
    """Hands: Windows has no open or closed hand cursor, so gpui showed the
    arrow for both. They take the system's hand, as links do."""
    edit("src/platform/windows/util.rs", [
        ("""        CursorStyle::PointingHand | CursorStyle::DragLink => (&HAND, IDC_HAND),""",
         """        // Kitab: the open and closed hands too (Windows has neither).
        CursorStyle::PointingHand
        | CursorStyle::DragLink
        | CursorStyle::OpenHand
        | CursorStyle::ClosedHand => (&HAND, IDC_HAND),"""),
    ])


def clipboard_bitmap_patch() -> None:
    """Bitmap: Windows apps that paste only a bitmap (Paint, Teams, Office, the
    clipboard history) got nothing from a copied image, which gpui put on the
    clipboard as "PNG" alone (a diagram's Copy image did nothing there). Every
    image but an SVG now goes on as a CF_DIB too; the PNG is written once."""
    edit("src/platform/windows/clipboard.rs", [
        ("""        Ole::{CF_HDROP, CF_UNICODETEXT},""",
         """        Ole::{CF_DIB, CF_HDROP, CF_UNICODETEXT},"""),
        ("""        ImageFormat::Png => {
            set_data_to_clipboard(item.bytes(), *CLIPBOARD_PNG_FORMAT)?;
            let png_bytes = convert_image_to_png_format(item.bytes(), ImageFormat::Png)?;
            set_data_to_clipboard(&png_bytes, *CLIPBOARD_PNG_FORMAT)?;
        }""",
         """        ImageFormat::Png => {
            set_data_to_clipboard(item.bytes(), *CLIPBOARD_PNG_FORMAT)?;
        }"""),
        ("""            set_data_to_clipboard(&png_bytes, *CLIPBOARD_PNG_FORMAT)?;
        }
    }
    Ok(())
}
""",
         """            set_data_to_clipboard(&png_bytes, *CLIPBOARD_PNG_FORMAT)?;
        }
    }
    // Kitab patch: a bitmap too (CF_DIB), for the many apps that paste only
    // that (Paint, Teams, Office, the clipboard history): with "PNG" alone,
    // pasting there did nothing. An SVG has no pixels to give.
    if item.format != ImageFormat::Svg {
        set_data_to_clipboard(&dib_from(item.bytes(), item.format)?, CF_DIB.0 as u32)?;
    }
    Ok(())
}

/// Kitab patch: `bytes` as a packed DIB: a BITMAPINFOHEADER, then 32-bit
/// BGRA rows bottom-up.
fn dib_from(bytes: &[u8], format: ImageFormat) -> Result<Vec<u8>> {
    let image = image::load_from_memory_with_format(bytes, format.into())?.to_rgba8();
    let (w, h) = image.dimensions();
    let mut out = Vec::with_capacity(40 + (w * h * 4) as usize);
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(w as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(h as i32).to_le_bytes()); // biHeight: bottom-up
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression: BI_RGB
    out.extend_from_slice(&(w * h * 4).to_le_bytes()); // biSizeImage
    out.extend_from_slice(&[0u8; 16]); // resolution, colours used and important
    for row in image.rows().rev() {
        for p in row {
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    Ok(out)
}
"""),
    ])


def taskbar_patch() -> None:
    """Taskbar: a maximised window and a taskbar that hides itself (GitHub #28).

    gpui left a row of pixels out of a maximised window at the taskbar's edge,
    as Chrome does, so Windows wouldn't take the window for a full-screen app
    and keep the taskbar from sliding in. Nothing is drawn in that row (the
    window has no redirection surface), so the desktop showed through. The
    window says it's no full-screen app instead, with the NonRudeHWND property
    set before it's first shown, and fills the screen. Full screen (Focus
    mode, presenting) takes NonRudeHWND off again, so the taskbar goes under
    the window there (GitHub #46)."""
    edit("src/platform/windows/events.rs", [
        ("""const AUTO_HIDE_TASKBAR_THICKNESS_PX: i32 = 1;
""",
         """const AUTO_HIDE_TASKBAR_THICKNESS_PX: i32 = 1;
// Kitab patch: the window sets NonRudeHWND instead of leaving a row out.
const KITAB_TASKBAR_ROW: bool = false;
"""),
        ("""        if is_maximized
            && let Some(ref taskbar_position) =""",
         """        if KITAB_TASKBAR_ROW
            && is_maximized
            && let Some(ref taskbar_position) ="""),
    ])
    edit("src/platform/windows/window.rs", [
        ("""        configure_dwm_dark_mode(hwnd, appearance);
""",
         """        configure_dwm_dark_mode(hwnd, appearance);
        // Kitab patch: never a full-screen app to the taskbar, so one that
        // hides itself still slides in over a maximised window. Read when
        // the window is first shown, so it's set before that.
        unsafe {
            SetPropW(hwnd, w!("NonRudeHWND"), Some(HANDLE(1 as _))).log_err();
        }
"""),
        ("""                };
                drop(lock);
                unsafe { set_window_long(this.hwnd, GWL_STYLE, style.0 as isize) };""",
         """                };
                // Kitab patch: full screen, the window is a full-screen app to
                // the taskbar, which goes under it (GitHub #46); otherwise it
                // isn't one (NonRudeHWND, set when the window is made).
                let entering = lock.fullscreen.is_some();
                drop(lock);
                unsafe {
                    if entering {
                        let _ = RemovePropW(this.hwnd, w!("NonRudeHWND"));
                    } else {
                        SetPropW(this.hwnd, w!("NonRudeHWND"), Some(HANDLE(1 as _))).log_err();
                    }
                }
                unsafe { set_window_long(this.hwnd, GWL_STYLE, style.0 as isize) };"""),
    ])


def image_pixel_patch() -> None:
    """Pictures pixel for pixel: `paint_image` floored a picture's origin and
    rounded its size up, while a page is rendered to the nearest whole pixel.
    At zooms where the page's width ends in .1 to .4 of a pixel, the bitmap
    was one pixel narrower than its box and the GPU stretched it, softening
    the whole page a little. A picture within a pixel of its box is drawn at
    its own size."""
    edit("src/window.rs", [
        ("""            bounds: bounds
                .map_origin(|origin| origin.floor())
                .map_size(|size| size.ceil()),
            content_mask,
            corner_radii,
            tile,
            opacity,""",
         """            // Kitab patch: a picture within a pixel of its box is drawn at
            // its own size, so it lands pixel for pixel instead of being
            // stretched by one (a page at 105 %: 1250 px in a 1250.1 px box).
            bounds: {
                let fit = |box_px: ScaledPixels, own: DevicePixels| {
                    let own = ScaledPixels(own.0 as f32);
                    if tile.padding == 0 && (box_px.0 - own.0).abs() <= 1.0 {
                        own
                    } else {
                        box_px.ceil()
                    }
                };
                Bounds {
                    origin: bounds.origin.map(|c| c.floor()),
                    size: Size {
                        width: fit(bounds.size.width, tile.bounds.size.width),
                        height: fit(bounds.size.height, tile.bounds.size.height),
                    },
                }
            },
            content_mask,
            corner_radii,
            tile,
            opacity,"""),
    ])


def aligned_hit_test_patch() -> None:
    """16. Align: text centred or right-aligned (`text_align`, a Markdown
    `<div align="center">`) is drawn with each wrapped row shifted, but
    `TextLayout::index_for_position` and `position_for_index` mapped as if
    it were left-aligned, so selecting centred text picked the wrong
    letters. The alignment is kept when the text paints, and each row's
    shift (the one `aligned_origin_x` paints with) is taken off the
    pointer, or put on the position."""
    edit("src/elements/text.rs", [
        ("""    size: Option<Size<Pixels>>,
    bounds: Option<Bounds<Pixels>>,
}""",
         """    size: Option<Size<Pixels>>,
    bounds: Option<Bounds<Pixels>>,
    // Kitab patch: the alignment it painted with.
    kitab_align: crate::TextAlign,
}

/// Kitab patch: how far row `row` of `line` is shifted right by `align`
/// in `width` (as `aligned_origin_x` paints it).
fn kitab_row_shift(line: &WrappedLine, row: usize, align: crate::TextAlign, width: Pixels) -> Pixels {
    if align == crate::TextAlign::Left {
        return Pixels::ZERO;
    }
    let layout = &line.layout.unwrapped_layout;
    let x_at = |b: &crate::WrapBoundary| layout.runs[b.run_ix].glyphs[b.glyph_ix].position.x;
    let bounds = &line.layout.wrap_boundaries;
    let start = if row == 0 {
        Pixels::ZERO
    } else {
        bounds.get(row - 1).map(x_at).unwrap_or(Pixels::ZERO)
    };
    let end = bounds.get(row).map(x_at).unwrap_or(layout.width);
    let row_width = end - start;
    match align {
        crate::TextAlign::Left => Pixels::ZERO,
        crate::TextAlign::Center => (width - row_width) / 2.0,
        crate::TextAlign::Right => width - row_width,
    }
}"""),
        ("""                        size: Some(Size::default()),
                        bounds: None,
                    });""",
         """                        size: Some(Size::default()),
                        bounds: None,
                        kitab_align: crate::TextAlign::Left,
                    });"""),
        ("""                    size: Some(size),
                    bounds: None,
                });""",
         """                    size: Some(size),
                    bounds: None,
                    kitab_align: crate::TextAlign::Left,
                });"""),
        ("""    fn paint(&self, text: &str, window: &mut Window, cx: &mut App) {
        let element_state = self.0.borrow();""",
         """    fn paint(&self, text: &str, window: &mut Window, cx: &mut App) {
        // Kitab patch: hit-testing needs the alignment it paints with.
        if let Some(state) = self.0.borrow_mut().as_mut() {
            state.kitab_align = window.text_style().text_align;
        }
        let element_state = self.0.borrow();"""),
        ("""            } else {
                let position_within_line = position - line_origin;
                match line.index_for_position(position_within_line, line_height) {""",
         """            } else {
                let mut position_within_line = position - line_origin;
                // Kitab patch: undo the row's alignment shift.
                if element_state.kitab_align != crate::TextAlign::Left {
                    let row = (position_within_line.y / line_height).floor().max(0.0) as usize;
                    position_within_line.x -=
                        kitab_row_shift(line, row, element_state.kitab_align, bounds.size.width);
                }
                match line.index_for_position(position_within_line, line_height) {"""),
        ("""                let ix_within_line = index - line_start_ix;
                return Some(line_origin + line.position_for_index(ix_within_line, line_height)?);""",
         """                let ix_within_line = index - line_start_ix;
                let mut p = line.position_for_index(ix_within_line, line_height)?;
                // Kitab patch: and put it on for a position.
                if element_state.kitab_align != crate::TextAlign::Left {
                    let row = (p.y / line_height).floor().max(0.0) as usize;
                    p.x += kitab_row_shift(line, row, element_state.kitab_align, bounds.size.width);
                }
                return Some(line_origin + p);"""),
    ])


def zed_backports() -> None:
    """Fixes from Zed's main branch since gpui 0.2.2 (crates.io has nothing
    newer), each kept as Zed wrote it where the code still matches. Each was
    measured or tested before it stayed (docs/perf/baseline.md)."""
    input_rate_backport()
    thread_priority_backport()
    atlas_free_backport()
    task_budget_backport()
    scene_backport()
    # Round 2: Linux and macOS bugs.
    glyph_offsets_backport()
    wrapped_hit_test_backport()
    wayland_backports()
    x11_scroll_focus_backport()
    prompt_click_backport()
    open_uri_backport()
    mac_backports()


def input_rate_backport() -> None:
    """zed#45369: keep presenting for a second after input only when input
    comes fast (60 a second or more: a scroll, a drag). Any input did it
    before, and with the Frames patch a single click or mouse move asked for
    a frame on every display refresh for a whole second."""
    edit("src/window.rs", [
        ("""    pub(crate) last_input_timestamp: Rc<Cell<Instant>>,""",
         """    // Kitab backport (zed#45369): input rate, not the last input's time.
    pub(crate) last_input_timestamp: Rc<RefCell<InputRateTracker>>,"""),
        ("""        let last_input_timestamp = Rc::new(Cell::new(Instant::now()));""",
         """        let last_input_timestamp = Rc::new(RefCell::new(InputRateTracker::default()));"""),
        ("""                    || (active.get()
                        && last_input_timestamp.get().elapsed() < Duration::from_secs(1));""",
         """                    || (active.get() && last_input_timestamp.borrow().is_high_rate());"""),
        ("""    pub fn dispatch_event(&mut self, event: PlatformInput, cx: &mut App) -> DispatchEventResult {
        self.last_input_timestamp.set(Instant::now());
""",
         """    pub fn dispatch_event(&mut self, event: PlatformInput, cx: &mut App) -> DispatchEventResult {
"""),
        ("""            self.dispatch_key_event(any_key_event, cx);
        }

        DispatchEventResult {
            propagate: cx.propagate_event,""",
         """            self.dispatch_key_event(any_key_event, cx);
        }

        // Kitab backport (zed#45369): input that changed something counts
        // towards the rate.
        if self.invalidator.is_dirty() {
            self.last_input_timestamp.borrow_mut().record_input();
        }

        DispatchEventResult {
            propagate: cx.propagate_event,"""),
        ("""#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DrawPhase {""",
         """/// Kitab backport (zed#45369): whether input is arriving at a high rate
/// (60 a second or more over the last 100 ms), sustained for a second after.
#[derive(Clone, Debug)]
pub(crate) struct InputRateTracker {
    timestamps: Vec<Instant>,
    window: Duration,
    inputs_per_second: u32,
    sustain_until: Instant,
    sustain_duration: Duration,
}

impl Default for InputRateTracker {
    fn default() -> Self {
        Self {
            timestamps: Vec::new(),
            window: Duration::from_millis(100),
            inputs_per_second: 60,
            sustain_until: Instant::now(),
            sustain_duration: Duration::from_secs(1),
        }
    }
}

impl InputRateTracker {
    pub fn record_input(&mut self) {
        let now = Instant::now();
        self.timestamps.push(now);
        let window = self.window;
        self.timestamps.retain(|&t| now.duration_since(t) <= window);
        let min_events = self.inputs_per_second as u128 * self.window.as_millis() / 1000;
        if self.timestamps.len() as u128 >= min_events {
            self.sustain_until = now + self.sustain_duration;
        }
    }

    pub fn is_high_rate(&self) -> bool {
        Instant::now() < self.sustain_until
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DrawPhase {"""),
    ])


def thread_priority_backport() -> None:
    """zed#44121: background work at normal priority, not High: a long
    search or thumbnail run no longer competes with every other program."""
    edit("src/platform/windows/dispatcher.rs", [
        ("""        ThreadPool, ThreadPoolTimer, TimerElapsedHandler, WorkItemHandler, WorkItemPriority,
""",
         """        ThreadPool, ThreadPoolTimer, TimerElapsedHandler, WorkItemHandler,
"""),
        ("""ThreadPool::RunWithPriorityAsync(&handler, WorkItemPriority::High).log_err();""",
         """ThreadPool::RunAsync(&handler).log_err(); // Kitab backport (zed#44121)"""),
    ])


def task_budget_backport() -> None:
    """zed#43678, #43682, #43883, #43886, #46609: the main thread runs its
    queued tasks in 10 ms turns; between turns it takes the window's paint
    and input messages, so a burst of finished work (renders, search hits)
    can't hold input and painting back. Before, every queued task ran in
    one go. Messages are dispatched as GPUI's own loop does (no
    TranslateMessage here: 0.2.2 doesn't use it)."""
    edit("src/platform/windows/platform.rs", [
        ("""    fn run_foreground_task(&self) -> Option<isize> {
        for runnable in self.main_receiver.drain() {
            runnable.run();
        }
        Some(0)
    }""",
         """    fn run_foreground_task(&self) -> Option<isize> {
        // Kitab backport (zed#43678 and follow-ups): a 10 ms budget.
        const MAIN_TASK_TIMEOUT: u128 = 10;
        let mut start = std::time::Instant::now();
        loop {
            if start.elapsed().as_millis() >= MAIN_TASK_TIMEOUT {
                let mut msg = MSG::default();
                let process_message = |msg: &MSG| unsafe {
                    DispatchMessageW(msg);
                };
                let peek_msg = |msg: &mut MSG, kind| unsafe {
                    PeekMessageW(msg, None, 0, 0, PM_REMOVE | kind).as_bool()
                };
                // A paint first and last only, so animations can't loop here.
                if peek_msg(&mut msg, PM_QS_PAINT) {
                    process_message(&msg);
                }
                while peek_msg(&mut msg, PM_QS_INPUT) {
                    process_message(&msg);
                }
                if peek_msg(&mut msg, PM_QS_PAINT) {
                    process_message(&msg);
                }
                start = std::time::Instant::now();
            }
            match self.main_receiver.try_recv() {
                Err(_) => break,
                Ok(runnable) => {
                    runnable.run();
                }
            }
        }
        Some(0)
    }"""),
    ])


def scene_backport() -> None:
    """Building the scene each frame: zed#44655's bounds tree (finding each
    primitive's draw order; an R-tree with 12 children a node instead of a
    binary tree), taken whole from Zed (tools/gpui_backports/bounds_tree.rs,
    same interface), and zed#66898's sort: small (key, index) pairs sorted,
    then each primitive moved once. 0.2.2's primitives aren't Copy, so they
    are swapped along each cycle instead of copied (the same order, ties
    still in insertion order)."""
    tree = pathlib.Path(__file__).resolve().parent / "gpui_backports" / "bounds_tree.rs"
    (DEST / "src" / "bounds_tree.rs").write_text(tree.read_text(encoding="utf8"), encoding="utf8")
    edit("src/scene.rs", [
        ("""    pub fn finish(&mut self) {
        self.shadows.sort_by_key(|shadow| shadow.order);
        self.quads.sort_by_key(|quad| quad.order);
        self.paths.sort_by_key(|path| path.order);
        self.underlines.sort_by_key(|underline| underline.order);
        self.monochrome_sprites
            .sort_by_key(|sprite| (sprite.order, sprite.tile.tile_id));
        self.polychrome_sprites
            .sort_by_key(|sprite| (sprite.order, sprite.tile.tile_id));
        self.surfaces.sort_by_key(|surface| surface.order);
    }
""",
         """    pub fn finish(&mut self) {
        // Kitab backport (zed#66898): sort keys, then move each primitive once.
        let keys = &mut Vec::new();
        kitab_sort_in_place(&mut self.shadows, keys, |shadow| (shadow.order, 0));
        kitab_sort_in_place(&mut self.quads, keys, |quad| (quad.order, 0));
        self.paths.sort_by_key(|path| path.order);
        kitab_sort_in_place(&mut self.underlines, keys, |underline| (underline.order, 0));
        // Kitab: by texture, not by tile. A tile's number is its place in its
        // own texture, so text spread over several came out interleaved, and
        // each change of texture is a draw call: hundreds a frame.
        kitab_sort_in_place(&mut self.monochrome_sprites, keys, |sprite| {
            (sprite.order, sprite.tile.texture_id.index)
        });
        kitab_sort_in_place(&mut self.polychrome_sprites, keys, |sprite| {
            (sprite.order, sprite.tile.texture_id.index)
        });
        self.surfaces.sort_by_key(|surface| surface.order);
    }
"""),
    ])
    scene = DEST / "src" / "scene.rs"
    scene.write_text(scene.read_text(encoding="utf8") + SORT_IN_PLACE, encoding="utf8")


SORT_IN_PLACE = """
/// Kitab backport (zed#66898): sort small `(key, index)` pairs instead of
/// the primitives, then put each primitive in place. Ties keep insertion
/// order (the index is part of the key), as `sort_by_key` did.
pub(crate) fn kitab_sort_in_place<T>(
    primitives: &mut [T],
    keys: &mut Vec<(u64, u32)>,
    key: impl Fn(&T) -> (u32, u32),
) {
    if primitives.is_sorted_by_key(&key) {
        return;
    }
    keys.clear();
    keys.extend(primitives.iter().enumerate().map(|(index, primitive)| {
        let (major, minor) = key(primitive);
        (((major as u64) << 32) | minor as u64, index as u32)
    }));
    keys.sort_unstable();
    // `keys[target].1` is where `target`'s primitive comes from. Follow each
    // cycle of that permutation, swapping (0.2.2's primitives aren't Copy),
    // and mark visited slots by pointing them at themselves.
    for start in 0..primitives.len() {
        if keys[start].1 as usize == start {
            continue;
        }
        let mut target = start;
        loop {
            let source = keys[target].1 as usize;
            keys[target].1 = target as u32;
            if source == start {
                break;
            }
            primitives.swap(target, source);
            target = source;
        }
    }
}

#[cfg(test)]
mod kitab_sort_tests {
    use super::kitab_sort_in_place;

    #[test]
    fn sorts_like_a_stable_sort() {
        let mut seed = 12345u64;
        for len in [0usize, 1, 2, 3, 10, 100, 1000] {
            let mut v: Vec<(u32, u32, usize)> = (0..len)
                .map(|i| {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    (((seed >> 33) % 20) as u32, ((seed >> 13) % 3) as u32, i)
                })
                .collect();
            let mut expected = v.clone();
            expected.sort_by_key(|p| (p.0, p.1));
            let keys = &mut Vec::new();
            kitab_sort_in_place(&mut v, keys, |p| (p.0, p.1));
            assert_eq!(v, expected, "len {len}");
        }
    }

    /// Text spread over three atlas textures draws in three calls.
    #[test]
    fn letters_batch_by_texture() {
        use super::*;
        use crate::{AtlasTextureKind, TileId, point, size};
        let mut scene = Scene::default();
        for i in 0..900u32 {
            let at = point(ScaledPixels((i % 30) as f32 * 20.0), ScaledPixels((i / 30) as f32 * 20.0));
            let bounds = Bounds::new(at, size(ScaledPixels(10.0), ScaledPixels(10.0)));
            scene.insert_primitive(MonochromeSprite {
                order: 0,
                pad: 0,
                bounds,
                content_mask: ContentMask { bounds },
                color: Hsla::default(),
                tile: AtlasTile {
                    texture_id: AtlasTextureId {
                        index: i % 3,
                        kind: AtlasTextureKind::Monochrome,
                    },
                    tile_id: TileId(i / 3),
                    padding: 0,
                    bounds: Default::default(),
                },
                transformation: TransformationMatrix::unit(),
            });
        }
        scene.finish();
        assert_eq!(scene.batches().count(), 3);
    }
}
"""


XIM_CTEXT_SHA256 = "2ac61a7062c40f3c37b6e82eeeef835d5cc7824b632a72784a89b3963c33284c"


def xim_ctext_fix() -> None:
    """zed issue #66087: on X11 with an input method (IBus, fcitx), Japanese
    and other multi-byte preedit text repeated ("nihongo" showed にほんにほんご).
    The bug is in xim-ctext 0.3.0, which gpui's X11 input uses; its fix
    (Riey/xim-rs@9ec8406, MIT) was never released, so the workspace patches
    xim-ctext to this fixed copy, made from the crates.io crate (checked
    against Cargo.lock's checksum) beside the gpui copy."""
    import hashlib
    import io
    import tarfile
    import urllib.request

    dest = ROOT / "vendor" / "xim-ctext-0.3.0"
    url = "https://static.crates.io/crates/xim-ctext/xim-ctext-0.3.0.crate"
    data = urllib.request.urlopen(url, timeout=120).read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != XIM_CTEXT_SHA256:
        sys.exit(f"xim-ctext-0.3.0.crate has SHA-256 {digest}, expected {XIM_CTEXT_SHA256}")
    if dest.exists():
        shutil.rmtree(dest)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        tar.extractall(dest.parent, filter="data")
    lib = dest / "src" / "lib.rs"
    s = lib.read_text(encoding="utf8")
    for old, new in [
        ("""    ($decoder:expr, $out:expr, $bytes:expr, $last:expr) => {
        loop {
            let (ret, _, _) = $decoder.decode_to_string($bytes, $out, $last);
""",
         """    ($decoder:expr, $out:expr, $bytes:expr, $last:expr) => {
        // Kitab: Riey/xim-rs@9ec8406, decode each byte once.
        let mut _current_bytes: &[u8] = $bytes;
        loop {
            let (ret, nread, _) = $decoder.decode_to_string(_current_bytes, $out, $last);
"""),
        ("""                            .unwrap_or_default(),
                    );
                }""",
         """                            .unwrap_or_default(),
                    );
                    _current_bytes = &_current_bytes[nread..];
                }"""),
    ]:
        if s.count(old) != 1:
            sys.exit(f"xim-ctext: patch anchor not found: {old[:60]!r}")
        s = s.replace(old, new)
    # Upstream's test for it: a long ISO-2022-JP string decodes once.
    marker = "\n#[cfg(test)]\nmod tests {"
    if marker not in s:
        sys.exit("xim-ctext: tests module not found")
    s = s.replace(marker, marker + """
    #[test]
    fn kitab_iso_2022_jp_long() {
        const UTF8: &str = "知ってるつもり";
        const COMP: &[u8] = &[
            27, 36, 40, 66, 67, 78, 36, 67, 36, 70, 36, 107, 36, 68, 36, 98, 36, 106, 27, 40, 66,
        ];
        assert_eq!(crate::compound_text_to_utf8(COMP).unwrap(), UTF8);
    }
""", 1)
    lib.write_text(s, encoding="utf8")
    print(f"patched xim-ctext copy: {dest}")


# SHA-256 of mupdf-sys-0.8.0.crate from crates.io: Cargo.lock's checksum for
# it before the workspace patched it to a path.
MUPDF_SYS_SHA256 = "1c20755e9694e43da4ce8ee2e0211d63883cccd68d314ea4d518c031efee7d8e"


def mupdf_sys_arm64() -> None:
    """Windows on Arm: mupdf-sys 0.8.0 builds MuPDF with MSBuild only for
    Win32 and x64, though MuPDF's mupdf.sln has ARM64 configurations. This
    backports messense/mupdf-rs#277 (merged after 0.8.0, unreleased) to a copy
    of the crates.io crate: aarch64 builds the ARM64 configuration, its
    libraries are found under platform/win32/ARM64/<configuration>, and for
    ARM64 only, bin2coff pads each embedded resource so its _size is aligned
    (link.exe LNK2048 otherwise; ArtifexSoftware/mupdf@17549408e3). Win32
    and x64 build exactly as before: same sources, same MSBuild call, same
    library path. #277's static-CRT part isn't needed: tools/build_release.py
    already passes /MT through _CL_. Drop this, and the [patch] line, once a
    mupdf-sys release has #277."""
    import hashlib
    import io
    import tarfile
    import urllib.request

    dest = ROOT / "vendor" / "mupdf-sys-0.8.0"
    url = "https://static.crates.io/crates/mupdf-sys/mupdf-sys-0.8.0.crate"
    data = urllib.request.urlopen(url, timeout=300).read()
    digest = hashlib.sha256(data).hexdigest()
    if digest != MUPDF_SYS_SHA256:
        sys.exit(f"mupdf-sys-0.8.0.crate has SHA-256 {digest}, expected {MUPDF_SYS_SHA256}")
    if dest.exists():
        shutil.rmtree(dest)
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as tar:
        tar.extractall(dest.parent, filter="data")
    rs = dest / "msbuild.rs"
    s = rs.read_text(encoding="utf8")
    for old, new in [
        (
            "    fn remove_libresources_fonts(&self, build_dir: &str) -> Result<()> {",
            """    /// Kitab (mupdf-rs#277): MuPDF 1.27's bin2coff puts a resource's
    /// `_size` right after its bytes, misaligned whenever the size isn't a
    /// multiple of 4, which ARM64 loads reject at link time (LNK2048 on
    /// `_binary_hyph_all_zip_size`). Pads the bytes first, as MuPDF's own
    /// fix does (ArtifexSoftware/mupdf@17549408e3, after 1.27.2).
    fn patch_bin2coff(&self, build_dir: &str) -> Result<()> {
        let file_path = Path::new(build_dir).join("scripts/bin2coff.c");
        let content = fs::read_to_string(&file_path)
            .map_err(|e| format!("Failed to read bin2coff.c: {e}"))?;
        if content.contains("padded_size") {
            return Ok(());
        }
        let replacements = [
            ("size_t size, alloc_size;", "size_t size, alloc_size, padded_size;"),
            (
                "\\talloc_size = sizeof(IMAGE_FILE_HEADER) + sizeof(IMAGE_SECTION_HEADER) + size + sizeof(SIZE_TYPE)",
                "\\tpadded_size = (size + sizeof(SIZE_TYPE)-1) & ~(size_t)(sizeof(SIZE_TYPE)-1);\\n\\talloc_size = sizeof(IMAGE_FILE_HEADER) + sizeof(IMAGE_SECTION_HEADER) + padded_size + sizeof(SIZE_TYPE)",
            ),
            (
                "sizeof(IMAGE_SECTION_HEADER) + size + sizeof(SIZE_TYPE)]",
                "sizeof(IMAGE_SECTION_HEADER) + padded_size + sizeof(SIZE_TYPE)]",
            ),
            (
                "sizeof(IMAGE_SECTION_HEADER) + size + sizeof(SIZE_TYPE) + 2*sizeof(IMAGE_SYMBOL)]",
                "sizeof(IMAGE_SECTION_HEADER) + padded_size + sizeof(SIZE_TYPE) + 2*sizeof(IMAGE_SYMBOL)]",
            ),
            ("(uint32_t)size+4;", "(uint32_t)padded_size+4;"),
            (
                "data_size = (SIZE_TYPE*)&buffer[sizeof(IMAGE_FILE_HEADER) + sizeof(IMAGE_SECTION_HEADER) + size];",
                "data_size = (SIZE_TYPE*)&buffer[sizeof(IMAGE_FILE_HEADER) + sizeof(IMAGE_SECTION_HEADER) + padded_size];",
            ),
            ("symbol_table[1].Value = (int32_t)size;", "symbol_table[1].Value = (int32_t)padded_size;"),
        ];
        let mut patched = content;
        for (from, to) in replacements {
            if !patched.contains(from) {
                Err(format!("bin2coff.c changed; cannot pad its resources ({from})"))?;
            }
            patched = patched.replace(from, to);
        }
        fs::write(&file_path, patched)
            .map_err(|e| format!("Failed to write patched bin2coff.c: {e}"))?;
        Ok(())
    }

    fn remove_libresources_fonts(&self, build_dir: &str) -> Result<()> {""",
        ),
        (
            """            "x86_64" => "x64",
            _ => Err(format!(""",
            """            "x86_64" => "x64",
            // Kitab (mupdf-rs#277): mupdf.sln has ARM64 configurations.
            "aarch64" => "ARM64",
            _ => Err(format!(""",
        ),
        (
            "        let platform_toolset = env::var(",
            """        // Kitab: only ARM64 needs the padding; Win32 and x64 are untouched.
        if platform == "ARM64" {
            self.patch_bin2coff(build_dir)?;
        }

        let platform_toolset = env::var(""",
        ),
        (
            """        if platform == "x64" {
            println!(
                "cargo:rustc-link-search=native={build_dir}/platform/win32/x64/{configuration}"
            );""",
            """        if platform != "Win32" {
            // x64 or ARM64 (Kitab, mupdf-rs#277).
            println!(
                "cargo:rustc-link-search=native={build_dir}/platform/win32/{platform}/{configuration}"
            );""",
        ),
    ]:
        if s.count(old) != 1:
            sys.exit(f"mupdf-sys msbuild.rs: patch anchor not found: {old[:60]!r}")
        s = s.replace(old, new)
    rs.write_text(s, encoding="utf8", newline="")
    print(f"patched mupdf-sys copy: {dest}")


def mupdf_locked_pdfs() -> None:
    """MuPDF called some locked PDFs damaged (GitHub #222), with no password
    prompt or after the right password. In the copy mupdf_sys_arm64 made:

    - A crypt filter may have any name its /CF dictionary defines (ISO
      32000-1, 7.6.5), not only StdCF.
    - AES-128 has one key length. A /Length that can't be right for it no
      longer refuses the file; lengths MuPDF accepted are used as before.
    - A file repaired while still locked is repaired once more when its
      password is accepted: the objects kept in encrypted object streams
      (often the page list) couldn't be read the first time."""
    src = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf"
    for name, edits in {
        "include/mupdf/pdf/document.h": [(
            """	pdf_journal *journal;
};""",
            """	pdf_journal *journal;

	/* Kitab: repaired before its password was given. */
	int kitab_repaired_locked;
};""",
        )],
        "source/pdf/pdf-xref.c": [(
            """	(void)pdf_authenticate_password(ctx, doc, "");
}""",
            """	/* Kitab: a repair (which calls this halfway) can't read encrypted
	 * object streams yet; pdf_authenticate_password repeats it. */
	if (!pdf_authenticate_password(ctx, doc, ""))
		doc->kitab_repaired_locked = doc->repair_attempted;
}""",
        )],
        "source/pdf/pdf-crypt.c": [
            (
                "	if (!is_identity && !is_stdcf)\n",
                """	/* Kitab: any name the CF dictionary defines will do. */
	if (!is_identity && !is_stdcf && !pdf_is_dict(ctx, pdf_dict_get(ctx, crypt->cf, name)))
""",
            ),
            (
                """			crypt->length = crypt->length * 8;

		if (crypt->length % 8 != 0)""",
                """			crypt->length = crypt->length * 8;

		/* Kitab: with V 4 the crypt filter says the length. */
		if (crypt->v == 4 && (crypt->length % 8 != 0 || crypt->length < 40 || crypt->length > 128))
			crypt->length = 128;

		if (crypt->length % 8 != 0)""",
            ),
            (
                """		cf->length = cf->length * 8;

	if ((cf->length % 8) != 0)""",
                """		cf->length = cf->length * 8;

	/* Kitab: AESV2 is always 128 bits. */
	if (cf->method == PDF_CRYPT_AESV2 && ((cf->length % 8) != 0 || cf->length < 40 || cf->length > 128))
		cf->length = 128;

	if ((cf->length % 8) != 0)""",
            ),
            (
                """		doc->crypt->access = 0;

	return doc->crypt->access;""",
                """		doc->crypt->access = 0;

	/* Kitab: repaired while locked, so do it again now that the object
	 * streams can be read. Once only: it starts the file afresh. */
	if (doc->crypt->access && doc->kitab_repaired_locked)
	{
		doc->kitab_repaired_locked = 0;
		doc->repair_attempted = 0;
		fz_try(ctx)
			pdf_repair_xref(ctx, doc);
		fz_catch(ctx)
		{
			fz_rethrow_if(ctx, FZ_ERROR_SYSTEM);
			fz_report_error(ctx);
		}
	}

	return doc->crypt->access;""",
            ),
        ],
    }.items():
        path = src / name
        s = path.read_text(encoding="utf8")
        for old, new in edits:
            if s.count(old) != 1:
                sys.exit(f"{name}: patch anchor not found: {old[:60]!r}")
            s = s.replace(old, new)
        path.write_text(s, encoding="utf8", newline="")
    print("patched MuPDF: locked PDFs")


def mupdf_shared_store() -> None:
    """MuPDF's store (fonts, colour spaces, images) is shared by every thread,
    and a font written out on its page is looked up by comparing dictionaries.
    To tell a stream from a dictionary that comparison reads the other
    document's object table, which that document's own thread may be changing
    or freeing: an access violation. Keys of two documents never match now.
    Indirect keys, the usual kind, are found by document and number as before."""
    path = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "pdf" / "pdf-store.c"
    s = path.read_text(encoding="utf8")
    old = "	return pdf_objcmp(ctx, (pdf_obj *)k0, (pdf_obj *)k1);\n"
    if s.count(old) != 1:
        sys.exit("pdf-store.c: patch anchor not found: pdf_cmp_key")
    new = """	/* Kitab: never look into another document; its thread may be using it. */
	if (pdf_get_bound_document(ctx, (pdf_obj *)k0) != pdf_get_bound_document(ctx, (pdf_obj *)k1))
		return 1;
"""
    path.write_text(s.replace(old, new + old), encoding="utf8", newline="")
    print("patched MuPDF: shared store")


def mupdf_image_mask_alpha() -> None:
    """A faint watermark came out solid (GitHub #230). In a non-isolated
    blend group MuPDF counted drawing the clip mask as painting at 100%
    opacity. Only the image drawn through the mask contributes to the
    group alpha. The mask itself is applied when the clip is popped."""
    path = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "fitz" / "draw-device.c"
    s = path.read_text(encoding="utf8")
    old = "fz_paint_image(ctx, state[1].mask, &bbox, state[1].shape, state[1].group_alpha, pixmap,"
    if s.count(old) != 1:
        sys.exit(f"draw-device.c: patch anchor not found: {old!r}")
    s = s.replace(old, "fz_paint_image(ctx, state[1].mask, &bbox, state[1].shape, NULL, pixmap,")
    path.write_text(s, encoding="utf8", newline="")
    print("patched MuPDF: masked image opacity")


def mupdf_book_style() -> None:
    """An EPUB's chapters are parsed when first needed, and again after the
    store let go of them, with the user style sheet of that moment. It is
    shared by every thread, so with two books open in different styles one
    got the other's: pages moved, and the last ones were out of reach. Each
    book now keeps the style sheet it was opened with."""
    path = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "html" / "epub-doc.c"
    s = path.read_text(encoding="utf8")
    for old, new in [
        ("	uint32_t css_sum;\n\n	/* A common pattern",
         "	uint32_t css_sum;\n	char *user_css; /* Kitab: this book's own. */\n\n	/* A common pattern"),
        ("	uint32_t css_sum = user_css_sum(ctx);\n	int use_doc_css",
         "	uint32_t css_sum = doc->css_sum; /* Kitab */\n	int use_doc_css"),
        ("base_uri, buf, fz_user_css(ctx), 1, 1, 0)", "base_uri, buf, doc->user_css, 1, 1, 0)"),
        ("	fz_free(ctx, doc->dc_title);\n",
         "	fz_free(ctx, doc->user_css);\n	fz_free(ctx, doc->dc_title);\n"),
        ("		doc->css_sum = user_css_sum(ctx);\n",
         "		doc->css_sum = user_css_sum(ctx);\n"
         "		if (fz_user_css(ctx))\n			doc->user_css = fz_strdup(ctx, fz_user_css(ctx));\n"),
    ]:
        if s.count(old) != 1:
            sys.exit(f"epub-doc.c: patch anchor not found: {old!r}")
        s = s.replace(old, new)
    path.write_text(s, encoding="utf8", newline="")
    print("patched MuPDF: a book's own style")


def mupdf_soft_hyphen() -> None:
    """A line broken at a soft hyphen is drawn with a "-", and the page's text
    said "-" too: the word couldn't be found (GitHub #173) and nothing could
    tell that hyphen from a printed one (GitHub #145). The glyph stays; the
    character it stands for is U+00AD."""
    path = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "html" / "html-layout.c"
    s = path.read_text(encoding="utf8")
    old = "						n = fz_chartorune(&c, walker.start + k);\n"
    if s.count(old) != 1:
        sys.exit(f"html-layout.c: patch anchor not found: {old!r}")
    s = s.replace(old, old +
        "						if (node->type == FLOW_SHYPHEN)\n"
        "							c = 0xAD; /* Kitab: a soft break, not a printed hyphen. */\n")
    path.write_text(s, encoding="utf8", newline="")
    print("patched MuPDF: soft hyphens in page text")


def mupdf_combo_labels() -> None:
    """A drop-down whose options are [export, shown] pairs was drawn as its
    export code ("BETA", not "Lunch") once MuPDF drew it: after filling it
    in, and on every load of a form that asks for its looks to be redrawn
    (GitHub #134). The list box beside it already draws what is shown."""
    path = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "pdf" / "pdf-appearance.c"
    s = path.read_text(encoding="utf8")
    old = """		/* TODO: Pop-down arrow */
		pdf_write_tx_widget_appearance(ctx, annot, buf, rect, bbox, matrix, res,
			pdf_field_value(ctx, annot->obj), 0);
"""
    new = """		/* TODO: Pop-down arrow */
		/* Kitab: an [export, shown] option draws what it shows. */
		const char *value = pdf_field_value(ctx, annot->obj);
		pdf_obj *opt = pdf_dict_get_inheritable(ctx, annot->obj, PDF_NAME(Opt));
		int i, n = pdf_array_len(ctx, opt);
		for (i = 0; i < n; ++i)
		{
			pdf_obj *pair = pdf_array_get(ctx, opt, i);
			if (pdf_array_len(ctx, pair) == 2 &&
				!strcmp(value, pdf_array_get_text_string(ctx, pair, 0)))
			{
				value = pdf_array_get_text_string(ctx, pair, 1);
				break;
			}
		}
		pdf_write_tx_widget_appearance(ctx, annot, buf, rect, bbox, matrix, res, value, 0);
"""
    if s.count(old) != 1:
        sys.exit("pdf-appearance.c: patch anchor not found (combo box text)")
    path.write_text(s.replace(old, new), encoding="utf8", newline="")
    print("patched MuPDF: a drop-down shows its labels")


def mupdf_list_highlights() -> None:
    """MuPDF drew a list box as its options alone, so nothing on the page said
    which ones were chosen (its own "TODO: Highlight selected items"). Each
    chosen option (/V, one or several) now sits on the light blue bar other
    readers use, and a long list is drawn from its first chosen option when
    none would show. Options and values inherited from the field count too."""
    path = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "pdf" / "pdf-appearance.c"
    s = path.read_text(encoding="utf8")
    edits = [
        ("""static void
pdf_write_tx_widget_appearance(fz_context *ctx, pdf_annot *annot, fz_buffer *buf,
	const fz_rect *rect, fz_rect *bbox, fz_matrix *matrix, pdf_obj **res,
	const char *text, int ff)
{
""", r"""/* Kitab: a list box's options as drawn, from option `first` on. */
typedef struct
{
	pdf_obj *opt, *value;
	int first;
} kitab_list;

static const char *
kitab_list_option(fz_context *ctx, pdf_obj *opt, int i, int shown)
{
	pdf_obj *item = pdf_array_get(ctx, opt, i);
	if (!pdf_is_array(ctx, item))
		return pdf_to_text_string(ctx, item);
	if (shown && pdf_array_len(ctx, item) < 2)
		shown = 0;
	return pdf_array_get_text_string(ctx, item, shown);
}

static int
kitab_list_chosen(fz_context *ctx, pdf_obj *opt, pdf_obj *value, int i)
{
	const char *name = kitab_list_option(ctx, opt, i, 0);
	int k, n = pdf_array_len(ctx, value);
	if (pdf_is_string(ctx, value))
		return !strcmp(name, pdf_to_text_string(ctx, value));
	for (k = 0; k < n; ++k)
		if (!strcmp(name, pdf_array_get_text_string(ctx, value, k)))
			return 1;
	return 0;
}

#define KITAB_LIST_LEADING 1.116f

/* The bars behind the chosen options, on the lines write_variable_text
 * gives them (a long option wraps). */
static void
kitab_list_bars(fz_context *ctx, fz_buffer *buf, const kitab_list *list,
	fz_text_language lang, const char *fontname, float size, float w, float h, float b)
{
	int i, n = pdf_array_len(ctx, list->opt);
	float inner_h = h - b * 4, inner_w = w - b * 4;
	float leading, baseline, y;
	fz_font *font;

	if (size == 0)
		size = 12;
	leading = baseline = size * KITAB_LIST_LEADING;
	if (baseline + 0.2f * size > inner_h)
		baseline = inner_h - 0.2f * size;
	/* The top of the first line. */
	y = b * 2 + inner_h - baseline + leading - 0.25f * size;

	font = fz_new_base14_font(ctx, full_font_name(&fontname));
	fz_try(ctx)
	{
		fz_append_string(ctx, buf, "q\n0.6 0.757 0.855 rg\n");
		for (i = list->first; i < n && y > 0; ++i)
		{
			const char *a = kitab_list_option(ctx, list->opt, i, 1);
			const char *end;
			int lines = 0;
			while (*a)
			{
				break_string(ctx, lang, font, size, a, &end, inner_w);
				if (end <= a)
					break;
				a = end;
				++lines;
			}
			if (lines == 0)
				lines = 1;
			if (kitab_list_chosen(ctx, list->opt, list->value, i))
				fz_append_printf(ctx, buf, "%g %g %g %g re\nf\n",
					b, y - lines * leading, w - b * 2, lines * leading);
			y -= lines * leading;
		}
		fz_append_string(ctx, buf, "Q\n");
	}
	fz_always(ctx)
		fz_drop_font(ctx, font);
	fz_catch(ctx)
		fz_rethrow(ctx);
}

static void
pdf_write_tx_widget_appearance(fz_context *ctx, pdf_annot *annot, fz_buffer *buf,
	const fz_rect *rect, fz_rect *bbox, fz_matrix *matrix, pdf_obj **res,
	const char *text, int ff, const kitab_list *list)
{
"""),
        ("""			ds = ds_buf;
		}
	}
	if (rc)
	{
		fz_try(ctx)
			write_rich_content(ctx, annot, buf, res, rc ? rc : text, ds, size, w, h, b * 2,
				(ff & PDF_TX_FIELD_IS_MULTILINE));
""", """			ds = ds_buf;
		}
	}
	/* Kitab: text laid out by the HTML engine breaks its lines its own way,
	 * so its list goes without bars rather than with misplaced ones. */
	if (list && !rc)
		kitab_list_bars(ctx, buf, list, lang, font, size, w, h, b);
	if (rc)
	{
		fz_try(ctx)
			write_rich_content(ctx, annot, buf, res, rc ? rc : text, ds, size, w, h, b * 2,
				(ff & PDF_TX_FIELD_IS_MULTILINE));
"""),
        ("bbox, matrix, res, value, 0);", "bbox, matrix, res, value, 0, NULL);"),
        ("bbox, matrix, res, text, ff);", "bbox, matrix, res, text, ff, NULL);"),
        ("""			pdf_obj *opt = pdf_dict_get(ctx, annot->obj, PDF_NAME(Opt));
			int i = pdf_dict_get_int(ctx, annot->obj, PDF_NAME(TI));
			int n = pdf_array_len(ctx, opt);
			/* TODO: Scrollbar */
			/* TODO: Highlight selected items */
			if (i < 0)
				i = 0;
			for (; i < n; ++i)
			{
""", """			pdf_obj *opt = pdf_dict_get_inheritable(ctx, annot->obj, PDF_NAME(Opt));
			int i = pdf_to_int(ctx, pdf_dict_get_inheritable(ctx, annot->obj, PDF_NAME(TI)));
			int n = pdf_array_len(ctx, opt);
			kitab_list list = { opt, pdf_dict_get_inheritable(ctx, annot->obj, PDF_NAME(V)), 0 };
			const char *font;
			float size, color[4], h;
			int k, rows, colors;
			/* TODO: Scrollbar */
			if (i < 0)
				i = 0;
			/* Kitab: start at the first chosen option when none shows. */
			pdf_annot_default_appearance(ctx, annot, &font, &size, &colors, color);
			k = pdf_dict_get_int(ctx, pdf_dict_get(ctx, annot->obj, PDF_NAME(MK)), PDF_NAME(R)) % 180;
			h = (k ? rect->x1 - rect->x0 : rect->y1 - rect->y0) - 4 * pdf_annot_border_width(ctx, annot);
			rows = fz_maxi(1, (int)(h / ((size > 0 ? size : 12) * KITAB_LIST_LEADING)));
			for (k = i; k < n && k - i < rows; ++k)
				if (kitab_list_chosen(ctx, opt, list.value, k))
					break;
			if (k >= n || k - i >= rows)
				for (k = 0; k < n; ++k)
					if (kitab_list_chosen(ctx, opt, list.value, k))
					{
						i = fz_maxi(0, fz_mini(k, n - rows));
						break;
					}
			list.first = i;
			for (; i < n; ++i)
			{
"""),
        ("""				fz_string_from_buffer(ctx, text), PDF_TX_FIELD_IS_MULTILINE);
""", """				fz_string_from_buffer(ctx, text), PDF_TX_FIELD_IS_MULTILINE, &list);
"""),
    ]
    for old, new in edits:
        if s.count(old) != 1:
            sys.exit(f"pdf-appearance.c: patch anchor not found (list box): {old[:60]!r}")
        s = s.replace(old, new)
    path.write_text(s, encoding="utf8", newline="")
    print("patched MuPDF: a list box shows its chosen options")


def mupdf_epub_hash_names() -> None:
    """A chapter's path arrives URL-decoded, so splitting a link at its first
    "#" cut "C# guide.xhtml" in two (GitHub #144). The chapter is the longest
    path the link starts with; the fragment follows it."""
    path = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "html" / "epub-doc.c"
    s = path.read_text(encoding="utf8")
    old = ("""	const char *s = strchr(dest, '#');
	size_t n = s ? (size_t)(s - dest) : strlen(dest);
	if (s && s[1] == 0)
		s = NULL;
""")
    new = ("""	/* Kitab: a chapter's own name may hold "#". */
	const char *s = NULL;
	size_t n = 0;
	for (ch = doc->spine; ch; ch = ch->next)
	{
		size_t len = 0;
		while (ch->path[len] && ch->path[len] == dest[len])
			++len;
		if (!ch->path[len] && len > n && (dest[len] == 0 || dest[len] == '#'))
			n = len;
	}
	if (n == 0)
		return fz_make_link_dest_none();
	if (dest[n] == '#' && dest[n + 1])
		s = dest + n;
""")
    if s.count(old) != 1:
        sys.exit("epub-doc.c: patch anchor not found: epub_resolve_link")
    path.write_text(s.replace(old, new), encoding="utf8", newline="")
    print("patched MuPDF: '#' in an EPUB chapter's name")


def mupdf_link_margins() -> None:
    """A link into a book is resolved to its element's place in the text, but
    not down by the page's top margin, so it lands a line or two (more with
    wide margins) above it. That suits a jump, and every place kept so far,
    but a note's preview then took the wrong note (GitHub #101). The margin
    goes with the target as its zoom, which books don't use; doc.rs adds it
    for the note alone."""
    html = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "html"
    files = {
        "epub-doc.c": [
            ('\t\t\t\t\treturn fz_make_link_dest_xyz(i, page, 0, y - page * ph, 0);\n',
             '\t\t\t\t\treturn fz_make_link_dest_xyz(i, page, 0, y - page * ph, margin);\n'),
            ('\t\t\t\tfz_drop_html(ctx, html);\n\t\t\t\tif (y >= 0)\n',
             '\t\t\t\tmargin = html->page_margin[T];\n\t\t\t\tfz_drop_html(ctx, html);\n\t\t\t\tif (y >= 0)\n'),
            ('\t\t\t\tfloat y;\n\t\t\t\tfz_html *html = epub_get_laid_out_html(ctx, doc, ch);\n',
             '\t\t\t\tfloat y, margin; /* Kitab: see mupdf_link_margins in tools/patch_gpui.py */\n\t\t\t\tfz_html *html = epub_get_laid_out_html(ctx, doc, ch);\n'),
        ],
        "html-doc.c": [
            ('\t\t\treturn fz_make_link_dest_xyz(0, page, 0, y - page * doc->html->page_h, 0);\n',
             '\t\t\t/* Kitab: see mupdf_link_margins in tools/patch_gpui.py */\n\t\t\treturn fz_make_link_dest_xyz(0, page, 0, y - page * doc->html->page_h, doc->html->page_margin[T]);\n'),
        ],
    }
    for name, edits in files.items():
        s = (html / name).read_text(encoding="utf8")
        for old, new in edits:
            if s.count(old) != 1:
                sys.exit(f"{name}: patch anchor not found (link margins): {old[:60]!r}")
            s = s.replace(old, new)
        (html / name).write_text(s, encoding="utf8", newline="")
    print("patched MuPDF: a book's links carry the page margin")


def mupdf_comic_pages() -> None:
    """MuPDF's comic reader (ZIP and TAR comics) made its page list two ways
    Kitab's own reader (comic.rs, `is_page` and `natural_cmp`) doesn't:

    - A run of digits was added up in an int, so 13-digit timestamps
      overflowed and pages came out of order (GitHub #135). Runs are now
      compared by length, then digit by digit.
    - macOS's `__MACOSX/` and `._name` files have picture extensions, and
      were counted as pages that drew blank (GitHub #175)."""
    path = ROOT / "vendor" / "mupdf-sys-0.8.0" / "mupdf" / "source" / "cbz" / "mucbz.c"
    s = path.read_text(encoding="utf8")
    for old, new in [
        ("""			x = *a++ - '0';
			while (cbz_isdigit(*a))
				x = x * 10 + *a++ - '0';
			y = *b++ - '0';
			while (cbz_isdigit(*b))
				y = y * 10 + *b++ - '0';
		}""",
         """			/* Kitab: without adding them up, which overflows. */
			const char *na, *nb;
			int order;
			while (*a == '0' && cbz_isdigit(a[1]))
				a++;
			while (*b == '0' && cbz_isdigit(b[1]))
				b++;
			na = a;
			nb = b;
			while (cbz_isdigit(*a))
				a++;
			while (cbz_isdigit(*b))
				b++;
			if (a - na != b - nb)
				return a - na < b - nb ? -1 : 1;
			order = memcmp(na, nb, a - na);
			if (order != 0)
				return order < 0 ? -1 : 1;
			continue;
		}"""),
        ("""		const char *ext = name ? strrchr(name, '.') : NULL;
		for (k = 0;""",
         """		const char *ext = name ? strrchr(name, '.') : NULL;
		/* Kitab: macOS's resource forks are not pages. */
		if (name)
		{
			const char *file = strrchr(name, '/');
			file = file ? file + 1 : name;
			if (!strncmp(file, "._", 2) || !strncmp(name, "__MACOSX/", 9) || strstr(name, "/__MACOSX/"))
				continue;
		}
		for (k = 0;"""),
    ]:
        if s.count(old) != 1:
            sys.exit(f"mucbz.c: patch anchor not found: {old[:60]!r}")
        s = s.replace(old, new)
    path.write_text(s, encoding="utf8", newline="")
    print("patched MuPDF: comic pages")


def glyph_offsets_backport() -> None:
    """zed#66799: Linux shaping kept cosmic-text's glyph positions but
    dropped each glyph's mark offset, so combining marks (Bangla vowel
    signs, Arabic and Thai marks, accents) drew beside their letter. The
    offsets are in ems; cosmic-text 0.14's own `physical()` applies them
    the same way."""
    edit("src/platform/linux/text_system.rs", [
        ("""                position: point(glyph.x.into(), glyph.y.into()),""",
         """                // Kitab backport (zed#66799): the mark offsets too.
                position: point(
                    (glyph.x + glyph.x_offset * f32::from(font_size)).into(),
                    (glyph.y - glyph.y_offset * f32::from(font_size)).into(),
                ),"""),
    ])


def wrapped_hit_test_backport() -> None:
    """zed#64672: hit-testing just past a wrapped line's last glyph (a
    zero-width glyph at a wrap) panicked on `unwrap`; it now answers the
    row's end."""
    edit("src/text_system/line_layout.rs", [
        ("""                Ok(self
                    .unwrapped_layout
                    .index_for_x(position_in_unwrapped_line.x)
                    .unwrap())""",
         """                // Kitab backport (zed#64672): past the last glyph, the row's end.
                self.unwrapped_layout
                    .index_for_x(position_in_unwrapped_line.x)
                    .ok_or(wrapped_line_end_index)"""),
    ])


def wayland_backports() -> None:
    """Wayland: zed#50609, window controls start as none (the compositor
    lists the ones it has), so unsupported buttons don't show; zed#39313,
    a compositor without server-side decorations (GNOME) gets client-side
    ones instead of none; zed#46560, a seat announced again doesn't leave a
    second text input behind (characters typed twice with an IME)."""
    edit("src/platform/linux/wayland/window.rs", [
        ("""                let mut window_controls = WindowControls::default();

                let states = extract_states::<xdg_toplevel::WmCapabilities>(&capabilities);""",
         """                // Kitab backport (zed#50609): only what the compositor lists.
                let mut window_controls = WindowControls {
                    maximize: false,
                    minimize: false,
                    fullscreen: false,
                    window_menu: false,
                };

                let states = extract_states::<xdg_toplevel::WmCapabilities>(&capabilities);"""),
        ("""        state.decorations = decorations;
        if let Some(decoration) = state.decoration.as_ref() {
            decoration.set_mode(decorations.to_xdg());
            update_window(state);
        }""",
         """        // Kitab backport (zed#39313): no server-side decorations, client-side ones.
        match state.decoration.as_ref() {
            Some(decoration) => {
                decoration.set_mode(decorations.to_xdg());
                state.decorations = decorations;
                update_window(state);
            }
            None => {
                if matches!(decorations, WindowDecorations::Server) {
                    log::info!(
                        "Server-side decorations requested, but the Wayland server does not support them. Falling back to client-side decorations."
                    );
                }
                state.decorations = WindowDecorations::Client;
                update_window(state);
            }
        }"""),
    ])
    edit("src/platform/linux/wayland/client.rs", [
        ("""                let keyboard = seat.get_keyboard(qh, ());

                state.text_input = state""",
         """                let keyboard = seat.get_keyboard(qh, ());

                // Kitab backport (zed#46560): one text input per seat.
                if let Some(text_input) = state.text_input.take() {
                    text_input.destroy();
                    state.ime_pre_edit = None;
                    state.composing = false;
                }

                state.text_input = state"""),
        ("""                let pointer = seat.get_pointer(qh, ());
                state.cursor_shape_device = state""",
         """                let pointer = seat.get_pointer(qh, ());
                // Kitab backport (zed#46560): and one cursor shape device.
                if let Some(cursor_shape_device) = state.cursor_shape_device.take() {
                    cursor_shape_device.destroy();
                }
                state.cursor_shape_device = state"""),
    ])


def x11_scroll_focus_backport() -> None:
    """zed#43841: X11's scroll valuator is global; after scrolling in another
    window, the first scroll back in Kitab jumped by all of it. Focus out
    forgets the last positions."""
    edit("src/platform/linux/x11/client.rs", [
        ("""            Event::FocusOut(event) => {
                let window = self.get_window(event.event)?;
                window.set_active(false);
                let mut state = self.0.borrow_mut();
                state.keyboard_focused_window = None;""",
         """            Event::FocusOut(event) => {
                let window = self.get_window(event.event)?;
                window.set_active(false);
                let mut state = self.0.borrow_mut();
                // Kitab backport (zed#43841): no huge delta on the next scroll.
                reset_all_pointer_device_scroll_positions(&mut state.pointer_device_states);
                state.keyboard_focused_window = None;"""),
    ])


def prompt_click_backport() -> None:
    """zed#41442: GPUI's own prompt (Linux without a native one) let a click
    on its button through to the window below."""
    edit("src/window/prompts.rs", [
        ("""                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PromptResponse(ix));
                    }))""",
         """                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(PromptResponse(ix));
                        cx.stop_propagation(); // Kitab backport (zed#41442)
                    }))"""),
    ])


def prompt_wrap_patch() -> None:
    """GPUI's own prompt (Linux without a native one) is 288 px wide, and its
    detail, a flex item with no minimum width of its own, didn't wrap: the
    recovery prompt's list of files was cut off (GitHub #180)."""
    edit("src/window/prompts.rs", [
        ("""                    .child(div().child(detail))""",
         """                    // Kitab: as wide as the box at most, so it wraps.
                    .child(
                        div()
                            .min_w_0()
                            .debug_selector(|| "prompt-detail".into())
                            .child(detail),
                    )"""),
    ])


def open_uri_backport() -> None:
    """zed#49752: links open with xdg-open first and the desktop portal only
    if that fails. The portal first showed "No apps available" where it has
    no backend for the type (the same missing-portal case as the file
    picker). The portal call is 0.2.2's (its ashpd version)."""
    edit("src/platform/linux/platform.rs", [
        ("""                match ashpd::desktop::open_uri::OpenFileRequest::default()
                    .activation_token(activation_token.clone().map(ashpd::ActivationToken::from))
                    .send_uri(&uri)
                    .await
                {
                    Ok(_) => return,
                    Err(e) => log::error!("Failed to open with dbus: {}", e),
                }

                for mut command in open::commands(uri.to_string()) {
                    if let Some(token) = activation_token.as_ref() {
                        command.env("XDG_ACTIVATION_TOKEN", token);
                    }
                    let program = format!("{:?}", command.get_program());
                    match smol::process::Command::from(command).spawn() {
                        Ok(mut cmd) => {
                            cmd.status().await.log_err();
                            return;
                        }
                        Err(e) => {
                            log::error!("Failed to open with {}: {}", program, e)
                        }
                    }
                }""",
         """                // Kitab backport (zed#49752): xdg-open first, the portal after.
                for mut command in open::commands(uri.to_string()) {
                    if let Some(token) = activation_token.as_ref() {
                        command.env("XDG_ACTIVATION_TOKEN", token);
                    }
                    let program = format!("{:?}", command.get_program());
                    match smol::process::Command::from(command).spawn() {
                        Ok(mut cmd) => match cmd.status().await {
                            Ok(status) if status.success() => return,
                            Ok(status) => {
                                log::error!("Command {} exited with status: {}", program, status)
                            }
                            Err(e) => log::error!("Failed to get status from {}: {}", program, e),
                        },
                        Err(e) => {
                            log::error!("Failed to open with {}: {}", program, e)
                        }
                    }
                }
                if let Err(e) = ashpd::desktop::open_uri::OpenFileRequest::default()
                    .activation_token(activation_token.map(ashpd::ActivationToken::from))
                    .send_uri(&uri)
                    .await
                {
                    log::error!("Failed to open with dbus: {}", e);
                }"""),
    ])


def mac_backports() -> None:
    """macOS: zed#51394, Cmd+key isn't handed to the input method (it ate
    shortcuts on non-US and dead-key layouts); zed#51035, no deadlock when
    resigning key status re-enters the window; zed#65744, Backspace and
    Delete show their own symbols in the menu bar (0.2.2 uses key_to_native
    only for menu key equivalents)."""
    edit("src/platform/mac/window.rs", [
        ("""                || (key_down_event.keystroke.key_char.is_none()
                    && !key_down_event.keystroke.modifiers.control
                    && !key_down_event.keystroke.modifiers.function)""",
         """                || (key_down_event.keystroke.key_char.is_none()
                    && !key_down_event.keystroke.modifiers.control
                    && !key_down_event.keystroke.modifiers.function
                    // Kitab backport (zed#51394): Cmd+key skips the IME.
                    && !key_down_event.keystroke.modifiers.platform)"""),
        ("""    if selector == sel!(windowDidBecomeKey:) && !is_active {
        unsafe {
            let _: () = msg_send![lock.native_window, resignKeyWindow];
            return;
        }
    }""",
         """    if selector == sel!(windowDidBecomeKey:) && !is_active {
        // Kitab backport (zed#51035): not under the lock (it re-enters).
        let native_window = lock.native_window;
        drop(lock);
        unsafe {
            let _: () = msg_send![native_window, resignKeyWindow];
        }
        return;
    }"""),
    ])
    edit("src/platform/mac/events.rs", [
        ("""        "backspace" => BACKSPACE_KEY,""",
         """        // Kitab backport (zed#65744): menu key equivalents' own codes.
        "backspace" => 0x08,"""),
        ("""        "delete" => NSDeleteFunctionKey,""",
         """        "delete" => 0x7f,"""),
    ])


def atlas_free_backport() -> None:
    """zed#58874: removing an image from the atlas gives its space back. The
    allocator kept it before, so thumbnails and small images scrolled past
    kept growing the shared textures."""
    edit("src/platform/windows/directx_atlas.rs", [
        ("""        let Some(id) = lock.tiles_by_key.remove(key).map(|tile| tile.texture_id) else {
            return;
        };
""",
         """        // Kitab backport (zed#58874): keep the tile to free its space.
        let Some(tile) = lock.tiles_by_key.remove(key) else {
            return;
        };
        let id = tile.texture_id;
"""),
        ("""        if let Some(mut texture) = texture_slot.take() {
            texture.decrement_ref_count();
            if texture.is_unreferenced() {
                textures.free_list.push(texture.id.index as usize);""",
         """        if let Some(mut texture) = texture_slot.take() {
            texture.allocator.deallocate(tile.tile_id.into());
            texture.decrement_ref_count();
            if texture.is_unreferenced() {
                textures.free_list.push(texture.id.index as usize);"""),
    ])
    # zed#58874's test: a big image removed leaves room for the next one in
    # the same texture (before, the next went to a new texture).
    atlas = DEST / "src/platform/windows/directx_atlas.rs"
    atlas.write_text(atlas.read_text(encoding="utf8") + ATLAS_TEST, encoding="utf8")


ATLAS_TEST = """
#[cfg(test)]
mod kitab_atlas_tests {
    use super::*;
    use crate::{ImageId, RenderImageParams};
    use std::borrow::Cow;
    use windows::Win32::{
        Foundation::HMODULE,
        Graphics::{
            Direct3D::D3D_DRIVER_TYPE_WARP,
            Direct3D11::{D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice},
        },
    };

    fn create_atlas() -> Option<DirectXAtlas> {
        let mut device: Option<ID3D11Device> = None;
        let mut device_context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut device_context),
            )
        }
        .ok()?;
        Some(DirectXAtlas::new(&device?, &device_context?))
    }

    fn key(image_id: usize) -> AtlasKey {
        AtlasKey::Image(RenderImageParams {
            image_id: ImageId(image_id),
            frame_index: 0,
        })
    }

    fn insert(atlas: &DirectXAtlas, key: &AtlasKey, size: Size<DevicePixels>) -> AtlasTile {
        atlas
            .get_or_insert_with(key, &mut || {
                let n = (size.width.0 as usize) * (size.height.0 as usize) * 4;
                Ok(Some((size, Cow::Owned(vec![0u8; n]))))
            })
            .expect("allocation should succeed")
            .expect("callback returns Some")
    }

    #[test]
    fn removed_tile_space_is_reused() {
        let Some(atlas) = create_atlas() else { return };
        let small = Size { width: DevicePixels(64), height: DevicePixels(64) };
        let big = Size { width: DevicePixels(700), height: DevicePixels(700) };
        let keeper = insert(&atlas, &key(1), small);
        let a = insert(&atlas, &key(2), big);
        assert_eq!(keeper.texture_id, a.texture_id);
        atlas.remove(&key(2));
        let b = insert(&atlas, &key(3), big);
        assert_eq!(b.texture_id, keeper.texture_id);
    }
}
"""


def husk_patch() -> None:
    """12. Pixels: images that live only on the GPU (see the module docs)."""
    edit("src/assets.rs", [
        ("""    pub(crate) scale_factor: f32,
    data: SmallVec<[Frame; 1]>,
}
""",
         """    pub(crate) scale_factor: f32,
    data: SmallVec<[Frame; 1]>,
    /// Kitab patch: set on a husk, an image whose pixels are only on the GPU.
    kitab_husk: Option<Size<DevicePixels>>,
}

static KITAB_IMAGE_MISSES: AtomicUsize = AtomicUsize::new(0);

/// Kitab patch: how many times a husk was painted after its texture had gone
/// (a lost device, an atlas that was cleared). It only ever grows.
pub fn kitab_image_misses() -> usize {
    KITAB_IMAGE_MISSES.load(SeqCst)
}

pub(crate) fn kitab_note_image_miss() {
    KITAB_IMAGE_MISSES.fetch_add(1, SeqCst);
}
"""),
        ("""            scale_factor: 1.0,
            data: data.into(),
        }
    }
""",
         """            scale_factor: 1.0,
            data: data.into(),
            kitab_husk: None,
        }
    }

    /// Kitab patch: stands in for `of` once its pixels are on the GPU: the
    /// same id and size and no bytes, so `of` (and its memory) can be dropped.
    pub fn kitab_husk(of: &RenderImage) -> Self {
        Self {
            id: of.id,
            scale_factor: of.scale_factor,
            data: SmallVec::new(),
            kitab_husk: Some(of.size(0)),
        }
    }

    /// Kitab patch: whether this is a husk (no pixels in memory).
    pub fn kitab_is_husk(&self) -> bool {
        self.kitab_husk.is_some()
    }
"""),
        ("""    pub fn size(&self, frame_index: usize) -> Size<DevicePixels> {
""",
         """    pub fn size(&self, frame_index: usize) -> Size<DevicePixels> {
        if let Some(size) = self.kitab_husk {
            return size;
        }
"""),
        ("""    pub fn delay(&self, frame_index: usize) -> Delay {
""",
         """    pub fn delay(&self, frame_index: usize) -> Delay {
        if self.kitab_husk.is_some() {
            return Delay::from_numer_denom_ms(0, 1);
        }
"""),
        ("""    pub fn frame_count(&self) -> usize {
""",
         """    pub fn frame_count(&self) -> usize {
        if self.kitab_husk.is_some() {
            return 1;
        }
"""),
    ])
    edit("src/window.rs", [
        ("""        let tile = self
            .sprite_atlas
            .get_or_insert_with(&params.into(), &mut || {
                Ok(Some((
                    data.size(frame_index),
                    Cow::Borrowed(
                        data.as_bytes(frame_index)
                            .expect("It's the caller's job to pass a valid frame index"),
                    ),
                )))
            })?
            .expect("Callback above only returns Some");
""",
         """        // Kitab patch: a husk has no bytes. Its texture is normally in the
        // atlas already; if it is gone, paint nothing and say so.
        let Some(tile) = self
            .sprite_atlas
            .get_or_insert_with(&params.into(), &mut || {
                Ok(data
                    .as_bytes(frame_index)
                    .map(|bytes| (data.size(frame_index), Cow::Borrowed(bytes))))
            })?
        else {
            crate::kitab_note_image_miss();
            return Ok(());
        };
"""),
    ])


def path_patch() -> None:
    """13. Paths: the path textures exist at window size only while paths are drawn."""
    edit("src/platform/windows/directx_renderer.rs", [
        ("""    path_intermediate_msaa_view: [Option<ID3D11RenderTargetView>; 1],

    // Cached window size and viewport
""",
         """    path_intermediate_msaa_view: [Option<ID3D11RenderTargetView>; 1],
    // Kitab patch: the path textures are 1x1 until a frame draws a path.
    kitab_path_full: bool,
    kitab_pathless_frames: u32,

    // Cached window size and viewport
"""),
        ("""            path_intermediate_srv,
            viewport,
            width,
            height,
        }))
""",
         """            path_intermediate_srv,
            kitab_path_full: false,
            kitab_pathless_frames: 0,
            viewport,
            width,
            height,
        }))
"""),
        ("""        self.path_intermediate_srv = path_intermediate_srv;
        self.viewport = viewport;
        Ok(())
    }
""",
         """        self.path_intermediate_srv = path_intermediate_srv;
        self.kitab_path_full = false;
        self.kitab_pathless_frames = 0;
        self.viewport = viewport;
        Ok(())
    }

    /// Kitab patch: the path textures at window size while frames draw
    /// paths, 1x1 otherwise (they cost 20 bytes per window pixel).
    fn kitab_fit_path_textures(
        &mut self,
        devices: &DirectXRendererDevices,
        has_paths: bool,
    ) -> Result<()> {
        let (width, height) = if has_paths {
            self.kitab_pathless_frames = 0;
            if self.kitab_path_full {
                return Ok(());
            }
            (self.width, self.height)
        } else {
            if !self.kitab_path_full {
                return Ok(());
            }
            self.kitab_pathless_frames += 1;
            if self.kitab_pathless_frames < 30 {
                return Ok(());
            }
            (1, 1)
        };
        let (texture, srv) = create_path_intermediate_texture(&devices.device, width, height)?;
        let (msaa_texture, msaa_view) =
            create_path_intermediate_msaa_texture_and_view(&devices.device, width, height)?;
        self.path_intermediate_texture = texture;
        self.path_intermediate_srv = srv;
        self.path_intermediate_msaa_texture = msaa_texture;
        self.path_intermediate_msaa_view = msaa_view;
        self.kitab_path_full = has_paths;
        Ok(())
    }
"""),
        ("""    let (path_intermediate_texture, path_intermediate_srv) =
        create_path_intermediate_texture(&devices.device, width, height)?;
    let (path_intermediate_msaa_texture, path_intermediate_msaa_view) =
        create_path_intermediate_msaa_texture_and_view(&devices.device, width, height)?;
""",
         """    // Kitab patch: 1x1 until a frame draws a path (kitab_fit_path_textures).
    let (path_intermediate_texture, path_intermediate_srv) =
        create_path_intermediate_texture(&devices.device, 1, 1)?;
    let (path_intermediate_msaa_texture, path_intermediate_msaa_view) =
        create_path_intermediate_msaa_texture_and_view(&devices.device, 1, 1)?;
"""),
        ("""    pub(crate) fn draw(&mut self, scene: &Scene) -> Result<()> {
        self.pre_draw()?;
""",
         """    pub(crate) fn draw(&mut self, scene: &Scene) -> Result<()> {
        // Kitab patch: path textures only while there are paths to draw.
        self.resources
            .kitab_fit_path_textures(&self.devices, !scene.paths.is_empty())?;
        self.pre_draw()?;
"""),
    ])


def menu_key_patch() -> None:
    """15. MenuKey: no plain keys as key equivalents in macOS's menu bar."""
    edit("src/platform/mac/platform.rs", [
        ("""                    if let Some(keystrokes) = keystrokes {
                        if keystrokes.len() == 1 {
""",
         """                    if let Some(keystrokes) = keystrokes {
                        // Kitab patch: only a key with Ctrl or Cmd in it.
                        if keystrokes.len() == 1
                            && (keystrokes[0].modifiers().control
                                || keystrokes[0].modifiers().platform)
                        {
"""),
    ])


def blade_atlas_pending_fix() -> None:
    """18. Atlas: GitHub #19, a crash closing tabs quickly on Linux.

    The Blade atlas (Linux) queues a new texture's start-up and its pixel
    uploads for the next frame. `remove` destroys a texture as soon as its
    last picture goes and empties its slot, but left what was queued for it:
    a tab closed before the next frame (several closed in a row) left the
    frame to look up an empty slot, which panicked ("unwrap on None" in
    flush_initializations), and the panic while unwinding aborted Kitab.
    Now the queued work for a texture goes with it."""
    edit("src/platform/blade/blade_atlas.rs", [
        ("""            if texture.is_unreferenced() {
                lock.storage[id.kind]
                    .free_list
                    .push(texture.id.index as usize);
                texture.destroy(&lock.gpu);""",
         """            if texture.is_unreferenced() {
                // Kitab patch (GitHub #19): what was queued for it this frame
                // goes too, or the frame finds its slot empty and panics.
                let gone = texture.id;
                lock.initializations.retain(|queued| *queued != gone);
                lock.uploads.retain(|upload| upload.id != gone);
                lock.storage[id.kind]
                    .free_list
                    .push(texture.id.index as usize);
                texture.destroy(&lock.gpu);"""),
    ])


def wayland_fallback_patch() -> None:
    """19. Wayland: an old compositor falls back to X11.

    gpui picks Wayland whenever WAYLAND_DISPLAY is set, then unwraps the
    globals it needs; a compositor without them (WSLg's has xdg_wm_base 1)
    panicked before the window opened. The compositor is asked first, and
    without them Kitab uses X11 (XWayland) when there's a DISPLAY."""
    edit("src/platform.rs", [
        ("""        #[cfg(feature = "wayland")]
        "Wayland" => Rc::new(WaylandClient::new()),
""",
         """        #[cfg(feature = "wayland")]
        "Wayland" if kitab_wayland_usable() => Rc::new(WaylandClient::new()),

        // Kitab patch: a compositor without what gpui needs; X11 instead.
        #[cfg(all(feature = "wayland", feature = "x11"))]
        "Wayland" if std::env::var_os("DISPLAY").is_some_and(|d| !d.is_empty()) => {
            log::warn!("the Wayland compositor lacks what Kitab needs; using X11");
            Rc::new(
                X11Client::new()
                    .context("Failed to initialize X11 client.")
                    .unwrap(),
            )
        }

        #[cfg(feature = "wayland")]
        "Wayland" => Rc::new(WaylandClient::new()),
"""),
        ("""/// Return which compositor we're guessing we'll use.""",
         """/// Kitab patch: the Wayland compositor offers what gpui's client binds
/// without fallback: xdg_wm_base 2+, wl_compositor 3+, wl_shm and wl_seat.
#[cfg(all(any(target_os = "linux", target_os = "freebsd"), feature = "wayland"))]
fn kitab_wayland_usable() -> bool {
    use wayland_client::{
        Connection, Dispatch, QueueHandle,
        globals::{GlobalListContents, registry_queue_init},
        protocol::wl_registry,
    };
    struct Probe;
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Probe {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };
    let Ok((globals, _queue)) = registry_queue_init::<Probe>(&conn) else {
        return false;
    };
    globals.contents().with_list(|list| {
        let has = |name: &str, version: u32| {
            list.iter().any(|g| g.interface == name && g.version >= version)
        };
        has("xdg_wm_base", 2) && has("wl_compositor", 3) && has("wl_shm", 1) && has("wl_seat", 1)
    })
}

/// Return which compositor we're guessing we'll use."""),
    ])


def touch_patch() -> None:
    """14. Touch and pen: pan and pinch on Windows touch screens; pens as mouse."""
    edit("src/platform/windows/events.rs", [
        ("""            WM_MOUSEWHEEL => self.handle_mouse_wheel_msg(handle, wparam, lparam),
""",
         """            // Kitab patch: touch screens and pens.
            KITAB_WM_GESTURENOTIFY => self.kitab_gesture_notify(handle),
            KITAB_WM_GESTURE => self.kitab_gesture(handle, lparam),
            KITAB_WM_POINTERUPDATE
            | KITAB_WM_POINTERDOWN
            | KITAB_WM_POINTERUP
            | KITAB_WM_POINTERCAPTURECHANGED => self.kitab_pen_event(handle, msg, wparam),
            WM_MOUSEWHEEL => self.handle_mouse_wheel_msg(handle, wparam, lparam),
"""),
        ("""    ) -> Option<isize> {
        let modifiers = current_modifiers();
        let mut lock = self.state.borrow_mut();
        let Some(mut func) = lock.callbacks.input.take() else {
            return Some(1);
        };
        let scale_factor = lock.scale_factor;
        let wheel_scroll_amount = match modifiers.shift {
""",
         """    ) -> Option<isize> {
        let mut modifiers = current_modifiers();
        // Kitab patch: Ctrl and Shift as the wheel message itself says
        // (MK_CONTROL, MK_SHIFT), not the window thread's key state. That
        // state goes stale when a key is let go while another window has
        // the keyboard (Ctrl held while switching away), and Windows wheels
        // the window under the pointer even unfocused: every notch zoomed
        // instead of scrolling until a key was pressed in Kitab. A pinch on
        // a touchpad is a wheel message with MK_CONTROL while the key itself
        // is up, which this keeps.
        modifiers.control = wparam.0 & 0x0008 != 0;
        modifiers.shift = wparam.0 & 0x0004 != 0;
        let mut lock = self.state.borrow_mut();
        let Some(mut func) = lock.callbacks.input.take() else {
            return Some(1);
        };
        let scale_factor = lock.scale_factor;
        let wheel_scroll_amount = match modifiers.shift {
"""),
        ("""    fn handle_mouse_wheel_msg(
""",
         """    /// Kitab patch: ask for every pan direction with inertia, and pinch.
    fn kitab_gesture_notify(&self, handle: HWND) -> Option<isize> {
        let config = [
            KitabGestureConfig {
                id: KITAB_GID_PAN,
                // GC_PAN, with one finger up and down and sideways, with inertia.
                want: 0x01 | 0x02 | 0x04 | 0x10,
                // GC_PAN_WITH_GUTTER: off, so a pan can go diagonally.
                block: 0x08,
            },
            KitabGestureConfig {
                id: KITAB_GID_ZOOM,
                want: 0x01,
                block: 0,
            },
        ];
        unsafe {
            SetGestureConfig(
                handle,
                0,
                config.len() as u32,
                config.as_ptr(),
                std::mem::size_of::<KitabGestureConfig>() as u32,
            );
        }
        // The system still has to see the message.
        None
    }

    /// Kitab patch: a finger pans, two fingers pinch.
    fn kitab_gesture(&self, handle: HWND, lparam: LPARAM) -> Option<isize> {
        let mut info: KitabGestureInfo = unsafe { std::mem::zeroed() };
        info.cb_size = std::mem::size_of::<KitabGestureInfo>() as u32;
        if unsafe { GetGestureInfo(lparam.0, &mut info) } == 0 {
            return None;
        }
        let (x, y) = (info.location_x as i32, info.location_y as i32);
        let (begin, end) = (info.flags & 0x1 != 0, info.flags & 0x4 != 0);
        let phase = if begin {
            TouchPhase::Started
        } else if end {
            TouchPhase::Ended
        } else {
            TouchPhase::Moved
        };
        let handled = match info.id {
            KITAB_GID_PAN => {
                // Kept up to date while a pen writes too: a palm still down when
                // the pen lifts then goes on from where it is, without a jump.
                let last = KITAB_GESTURE.with(|g| g.replace((x, y, 0)));
                let writing = KITAB_PEN_STATE.with(|p| p.get().is_some());
                if begin || writing {
                    Some(0)
                } else {
                    // The page follows the finger.
                    let by = ((x - last.0) as f32, (y - last.1) as f32);
                    self.kitab_send_scroll(handle, (x, y), by, false, phase)
                }
            }
            KITAB_GID_ZOOM => {
                // The distance between the two fingers.
                let apart = info.arguments & 0xFFFF_FFFF;
                let last = KITAB_GESTURE.with(|g| g.replace((x, y, apart)));
                if begin || last.2 == 0 || apart == 0 {
                    Some(0)
                } else {
                    let ratio = apart as f32 / last.2 as f32;
                    self.kitab_send_scroll(handle, (x, y), (0.0, ratio.ln() * 200.0), true, phase)
                }
            }
            _ => None,
        };
        if handled.is_some() {
            unsafe { CloseGestureInfoHandle(lparam.0) };
        }
        handled
    }

    /// Kitab patch: a touch gesture as a scroll event at screen point `at`.
    /// A pan is in device pixels; a pinch (`pinch`) is 200 x ln(ratio) with
    /// Ctrl held, as it is.
    fn kitab_send_scroll(
        &self,
        handle: HWND,
        at: (i32, i32),
        by: (f32, f32),
        pinch: bool,
        phase: TouchPhase,
    ) -> Option<isize> {
        let mut modifiers = current_modifiers();
        if pinch {
            modifiers.control = true;
        }
        let mut lock = self.state.borrow_mut();
        let Some(mut func) = lock.callbacks.input.take() else {
            return Some(0);
        };
        let scale_factor = lock.scale_factor;
        drop(lock);
        let mut point = POINT { x: at.0, y: at.1 };
        unsafe { ScreenToClient(handle, &mut point).ok().log_err() };
        let scale = if pinch { 1.0 } else { scale_factor };
        let input = PlatformInput::ScrollWheel(ScrollWheelEvent {
            position: logical_point(point.x as f32, point.y as f32, scale_factor),
            delta: ScrollDelta::Pixels(Point {
                x: px(by.0 / scale),
                y: px(by.1 / scale),
            }),
            modifiers,
            touch_phase: phase,
        });
        func(input);
        self.state.borrow_mut().callbacks.input = Some(func);
        Some(0)
    }

    /// Kitab patch: handle Windows Ink pen input (PT_PEN) as mouse events so
    /// pen drags draw and click instead of being promoted to pan gestures.
    fn kitab_pen_event(&self, handle: HWND, msg: u32, wparam: WPARAM) -> Option<isize> {
        let pointer_id = (wparam.0 & 0xFFFF) as u32;
        if msg == KITAB_WM_POINTERCAPTURECHANGED {
            let active = KITAB_PEN_STATE.with(|p| {
                let state = p.get();
                if state.is_some_and(|(id, _, _, _)| id == pointer_id) {
                    p.set(None);
                    state
                } else {
                    None
                }
            })?;
            let (_, button, x, y) = active;
            self.kitab_pen_mouse_up(button, x, y);
            return Some(0);
        }
        let mut pointer_type: u32 = 0;
        if unsafe { GetPointerType(pointer_id, &mut pointer_type) } == 0
            || pointer_type != KITAB_PT_PEN
        {
            return None;
        }
        let mut info: KitabPointerInfo = unsafe { std::mem::zeroed() };
        if unsafe { GetPointerInfo(pointer_id, &mut info) } == 0 {
            return None;
        }
        let mut point = info.pt_pixel_location;
        unsafe { ScreenToClient(handle, &mut point).ok().log_err() };
        let (x, y) = (point.x, point.y);
        let in_contact = info.pointer_flags & KITAB_POINTER_FLAG_INCONTACT != 0;
        let change = kitab_pen_button_change(info.button_change_type);
        let active = KITAB_PEN_STATE.with(|p| p.get());
        let same_active = active.filter(|(id, _, _, _)| *id == pointer_id);

        match msg {
            KITAB_WM_POINTERDOWN => {
                let button = match change {
                    Some((btn, true)) => btn,
                    _ => kitab_pen_pressed_button(info.pointer_flags).unwrap_or(MouseButton::Left),
                };
                if let Some((_, prev, px, py)) = same_active
                    && prev != button
                {
                    self.kitab_pen_mouse_up(prev, px, py);
                }
                KITAB_PEN_STATE.with(|p| p.set(Some((pointer_id, button, x, y))));
                self.kitab_pen_mouse_down(button, x, y);
                Some(0)
            }
            KITAB_WM_POINTERUPDATE => {
                if let Some((button, is_down)) = change {
                    if is_down {
                        if let Some((_, prev, px, py)) = same_active
                            && prev != button
                        {
                            self.kitab_pen_mouse_up(prev, px, py);
                        }
                        KITAB_PEN_STATE.with(|p| p.set(Some((pointer_id, button, x, y))));
                        self.kitab_pen_mouse_down(button, x, y);
                    } else {
                        if same_active.is_some_and(|(_, prev, _, _)| prev == button) {
                            KITAB_PEN_STATE.with(|p| p.set(None));
                        }
                        self.kitab_pen_mouse_up(button, x, y);
                    }
                    return Some(0);
                }
                let pressed_button = kitab_pen_pressed_button(info.pointer_flags)
                    .or_else(|| same_active.filter(|_| in_contact).map(|(_, btn, _, _)| btn));
                if let Some(button) = pressed_button {
                    KITAB_PEN_STATE.with(|p| p.set(Some((pointer_id, button, x, y))));
                    self.kitab_pen_mouse_move(Some(button), x, y);
                    Some(0)
                } else if let Some((_, button, _, _)) = same_active {
                    KITAB_PEN_STATE.with(|p| p.set(None));
                    self.kitab_pen_mouse_up(button, x, y);
                    Some(0)
                } else {
                    // Pure hover: let Windows move the cursor and send WM_SETCURSOR.
                    None
                }
            }
            KITAB_WM_POINTERUP => {
                KITAB_PEN_STATE.with(|p| {
                    if p.get().is_some_and(|(id, _, _, _)| id == pointer_id) {
                        p.set(None);
                    }
                });
                let release = match change {
                    Some((button, false)) => Some(button),
                    _ => same_active.map(|(_, button, _, _)| button),
                };
                if let Some(button) = release {
                    self.kitab_pen_mouse_up(button, x, y);
                }
                Some(0)
            }
            _ => None,
        }
    }

    fn kitab_pen_mouse_down(&self, button: MouseButton, x: i32, y: i32) {
        let mut lock = self.state.borrow_mut();
        let Some(mut func) = lock.callbacks.input.take() else {
            return;
        };
        let physical_point = point(DevicePixels(x), DevicePixels(y));
        let click_count = lock.click_state.update(button, physical_point);
        let scale_factor = lock.scale_factor;
        drop(lock);
        let input = PlatformInput::MouseDown(MouseDownEvent {
            button,
            position: logical_point(x as f32, y as f32, scale_factor),
            modifiers: current_modifiers(),
            click_count,
            first_mouse: false,
        });
        func(input);
        self.state.borrow_mut().callbacks.input = Some(func);
    }

    fn kitab_pen_mouse_move(&self, pressed_button: Option<MouseButton>, x: i32, y: i32) {
        let mut lock = self.state.borrow_mut();
        let Some(mut func) = lock.callbacks.input.take() else {
            return;
        };
        let scale_factor = lock.scale_factor;
        drop(lock);
        let input = PlatformInput::MouseMove(MouseMoveEvent {
            position: logical_point(x as f32, y as f32, scale_factor),
            pressed_button,
            modifiers: current_modifiers(),
        });
        func(input);
        self.state.borrow_mut().callbacks.input = Some(func);
    }

    fn kitab_pen_mouse_up(&self, button: MouseButton, x: i32, y: i32) {
        let mut lock = self.state.borrow_mut();
        let Some(mut func) = lock.callbacks.input.take() else {
            return;
        };
        let click_count = lock.click_state.current_count;
        let scale_factor = lock.scale_factor;
        drop(lock);
        let input = PlatformInput::MouseUp(MouseUpEvent {
            button,
            position: logical_point(x as f32, y as f32, scale_factor),
            modifiers: current_modifiers(),
            click_count,
        });
        func(input);
        self.state.borrow_mut().callbacks.input = Some(func);
    }

    fn handle_mouse_wheel_msg(
"""),
    ])
    p = DEST / "src/platform/windows/events.rs"
    p.write_text(p.read_text(encoding="utf8").rstrip("\n") + """

// Kitab patch: touch gestures (WM_GESTURE). Declared here so the `windows`
// crate needs no further features.
const KITAB_WM_GESTURE: u32 = 0x0119;
const KITAB_WM_GESTURENOTIFY: u32 = 0x011A;
const KITAB_GID_ZOOM: u32 = 3;
const KITAB_GID_PAN: u32 = 4;

// Kitab patch: Windows Ink pen input (WM_POINTER*). Declared here so the
// `windows` crate needs no further features.
const KITAB_WM_POINTERUPDATE: u32 = 0x0245;
const KITAB_WM_POINTERDOWN: u32 = 0x0246;
const KITAB_WM_POINTERUP: u32 = 0x0247;
const KITAB_WM_POINTERCAPTURECHANGED: u32 = 0x024C;
const KITAB_PT_PEN: u32 = 3;
const KITAB_POINTER_FLAG_INCONTACT: u32 = 0x0000_0004;
const KITAB_POINTER_FLAG_FIRSTBUTTON: u32 = 0x0000_0010;
const KITAB_POINTER_FLAG_SECONDBUTTON: u32 = 0x0000_0020;
const KITAB_POINTER_FLAG_THIRDBUTTON: u32 = 0x0000_0040;
const KITAB_POINTER_FLAG_FOURTHBUTTON: u32 = 0x0000_0080;
const KITAB_POINTER_FLAG_FIFTHBUTTON: u32 = 0x0000_0100;

/// Win32 `POINTER_INFO`.
#[repr(C)]
struct KitabPointerInfo {
    pointer_type: u32,
    pointer_id: u32,
    frame_id: u32,
    pointer_flags: u32,
    source_device: *mut std::ffi::c_void,
    hwnd_target: HWND,
    pt_pixel_location: POINT,
    pt_himetric_location: POINT,
    pt_pixel_location_raw: POINT,
    pt_himetric_location_raw: POINT,
    dw_time: u32,
    history_count: u32,
    input_data: i32,
    dw_key_states: u32,
    performance_count: u64,
    button_change_type: i32,
}

fn kitab_pen_button_change(change: i32) -> Option<(MouseButton, bool)> {
    match change {
        1 => Some((MouseButton::Left, true)),
        2 => Some((MouseButton::Left, false)),
        3 => Some((MouseButton::Right, true)),
        4 => Some((MouseButton::Right, false)),
        5 => Some((MouseButton::Middle, true)),
        6 => Some((MouseButton::Middle, false)),
        7 => Some((MouseButton::Navigate(NavigationDirection::Back), true)),
        8 => Some((MouseButton::Navigate(NavigationDirection::Back), false)),
        9 => Some((MouseButton::Navigate(NavigationDirection::Forward), true)),
        10 => Some((MouseButton::Navigate(NavigationDirection::Forward), false)),
        _ => None,
    }
}

fn kitab_pen_pressed_button(flags: u32) -> Option<MouseButton> {
    if flags & KITAB_POINTER_FLAG_FIRSTBUTTON != 0 {
        Some(MouseButton::Left)
    } else if flags & KITAB_POINTER_FLAG_SECONDBUTTON != 0 {
        Some(MouseButton::Right)
    } else if flags & KITAB_POINTER_FLAG_THIRDBUTTON != 0 {
        Some(MouseButton::Middle)
    } else if flags & KITAB_POINTER_FLAG_FOURTHBUTTON != 0 {
        Some(MouseButton::Navigate(NavigationDirection::Back))
    } else if flags & KITAB_POINTER_FLAG_FIFTHBUTTON != 0 {
        Some(MouseButton::Navigate(NavigationDirection::Forward))
    } else if flags & KITAB_POINTER_FLAG_INCONTACT != 0 {
        Some(MouseButton::Left)
    } else {
        None
    }
}

/// Win32 `GESTUREINFO`.
#[repr(C)]
struct KitabGestureInfo {
    cb_size: u32,
    flags: u32,
    id: u32,
    hwnd_target: *mut std::ffi::c_void,
    location_x: i16,
    location_y: i16,
    instance_id: u32,
    sequence_id: u32,
    arguments: u64,
    cb_extra_args: u32,
}

/// Win32 `GESTURECONFIG`.
#[repr(C)]
struct KitabGestureConfig {
    id: u32,
    want: u32,
    block: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetGestureInfo(gesture: isize, info: *mut KitabGestureInfo) -> i32;
    fn CloseGestureInfoHandle(gesture: isize) -> i32;
    fn SetGestureConfig(
        hwnd: HWND,
        reserved: u32,
        count: u32,
        config: *const KitabGestureConfig,
        size: u32,
    ) -> i32;
    fn GetPointerType(pointer_id: u32, pointer_type: *mut u32) -> i32;
    fn GetPointerInfo(pointer_id: u32, pointer_info: *mut KitabPointerInfo) -> i32;
}

thread_local! {
    /// Where the gesture under way last was (screen x and y) and, for a
    /// pinch, how far apart the fingers were.
    static KITAB_GESTURE: std::cell::Cell<(i32, i32, u64)> = const { std::cell::Cell::new((0, 0, 0)) };
    /// Active pen press: (pointer_id, button, last client x, last client y).
    static KITAB_PEN_STATE: std::cell::Cell<Option<(u32, MouseButton, i32, i32)>> = const { std::cell::Cell::new(None) };
}
""", encoding="utf8")


if __name__ == "__main__":
    main()
