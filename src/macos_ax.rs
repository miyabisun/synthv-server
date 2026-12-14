//! Native macOS Accessibility (`AXUIElement`) bindings for driving Synthesizer V Studio 2 Pro
//! without `osascript` or `System Events` Automation prompts.

/// Returns `true` when the current process holds macOS Accessibility trust.
#[must_use]
pub fn is_accessibility_trusted() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::is_trusted()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Clicks `Scripts > SynthV Server > Start Bridge` in the menu bar of the given PID.
///
/// # Errors
/// Returns a descriptive error string if Accessibility is not trusted or the menu item is missing.
pub fn click_start_bridge_menu(pid: i32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::click_start_bridge_menu(pid)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
        Err("native Accessibility automation is only supported on macOS".to_owned())
    }
}

/// Returns `true` when the macOS GUI session is currently locked (`CGSSessionScreenIsLocked`).
#[must_use]
pub fn is_screen_locked() -> bool {
    #[cfg(target_os = "macos")]
    {
        macos::is_screen_locked()
    }
    #[cfg(not(target_os = "macos"))]
    {
        false
    }
}

/// Opens an `.svp` file in Synthesizer V Studio 2 Pro via `open -a` and confirms any modal prompt.
///
/// # Errors
/// Returns a descriptive error string if Accessibility is not trusted or opening fails.
pub fn open_svp_file(pid: i32, path: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::open_svp_file(pid, path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (pid, path);
        Err("native Accessibility automation is only supported on macOS".to_owned())
    }
}

/// Searches the windows of the given PID for the `Export to Files` button and presses it.
///
/// # Errors
/// Returns a descriptive error string if Accessibility is not trusted, the screen is locked,
/// or the button cannot be triggered.
pub fn click_export_to_files_button(
    pid: i32,
    export_dir: &std::path::Path,
    stem: &str,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::click_export_to_files_button(pid, export_dir, stem)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (pid, export_dir, stem);
        Err("native Accessibility automation is only supported on macOS".to_owned())
    }
}

#[cfg(target_os = "macos")]
mod macos {
    use std::{ffi::c_void, ptr, thread, time::Duration};

    type CFTypeRef = *const c_void;
    type CFStringRef = *const c_void;
    type CFArrayRef = *const c_void;
    type AXUIElementRef = *const c_void;
    type CFIndex = isize;
    type CFTypeID = usize;
    type AXError = i32;

    const K_AX_ERROR_SUCCESS: AXError = 0;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    const K_AX_VALUE_CGPOINT_TYPE: i32 = 1;
    const K_AX_VALUE_CGSIZE_TYPE: i32 = 2;

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> bool;
        fn AXUIElementCreateApplication(pid: i32) -> AXUIElementRef;
        fn AXUIElementCopyAttributeValue(
            element: AXUIElementRef,
            attribute: CFStringRef,
            value: *mut CFTypeRef,
        ) -> AXError;
        fn AXUIElementPerformAction(element: AXUIElementRef, action: CFStringRef) -> AXError;
        fn AXValueGetTypeID() -> CFTypeID;
        fn AXValueGetValue(value: CFTypeRef, value_type: i32, value_ptr: *mut c_void) -> bool;
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreateMouseEvent(
            source: CFTypeRef,
            mouse_type: u32,
            mouse_cursor_position: CGPoint,
            mouse_button: u32,
        ) -> CFTypeRef;
        fn CGEventCreateKeyboardEvent(
            source: CFTypeRef,
            virtual_key: u16,
            key_down: bool,
        ) -> CFTypeRef;
        fn CGEventSetFlags(event: CFTypeRef, flags: u64);
        fn CGEventPost(tap: u32, event: CFTypeRef);
        fn CGSessionCopyCurrentDictionary() -> CFTypeRef;
    }

    const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
    const K_CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
    const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
    const K_CG_MOUSE_BUTTON_LEFT: u32 = 0;
    const K_CG_HID_EVENT_TAP: u32 = 0;

    fn attr_point(elem: AXUIElementRef, attr: &str) -> Option<CGPoint> {
        let val = copy_attr(elem, attr).ok()?;
        let mut pt = CGPoint::default();
        // SAFETY: `val` is non-null; type ID is verified as AXValue before reading CGPoint.
        let ok = unsafe {
            CFGetTypeID(val.as_ptr()) == AXValueGetTypeID()
                && AXValueGetValue(
                    val.as_ptr(),
                    K_AX_VALUE_CGPOINT_TYPE,
                    (&raw mut pt).cast::<c_void>(),
                )
        };
        ok.then_some(pt)
    }

    fn attr_size(elem: AXUIElementRef, attr: &str) -> Option<CGSize> {
        let val = copy_attr(elem, attr).ok()?;
        let mut sz = CGSize::default();
        // SAFETY: `val` is non-null; type ID is verified as AXValue before reading CGSize.
        let ok = unsafe {
            CFGetTypeID(val.as_ptr()) == AXValueGetTypeID()
                && AXValueGetValue(
                    val.as_ptr(),
                    K_AX_VALUE_CGSIZE_TYPE,
                    (&raw mut sz).cast::<c_void>(),
                )
        };
        ok.then_some(sz)
    }

    fn click_point(x: f64, y: f64) {
        let pt = CGPoint { x, y };
        // SAFETY: CoreGraphics mouse event creation and posting with valid tap and coordinates.
        unsafe {
            let moved = CGEventCreateMouseEvent(
                ptr::null(),
                K_CG_EVENT_MOUSE_MOVED,
                pt,
                K_CG_MOUSE_BUTTON_LEFT,
            );
            if !moved.is_null() {
                CGEventPost(K_CG_HID_EVENT_TAP, moved);
                CFRelease(moved);
            }
            thread::sleep(Duration::from_millis(30));
            let down = CGEventCreateMouseEvent(
                ptr::null(),
                K_CG_EVENT_LEFT_MOUSE_DOWN,
                pt,
                K_CG_MOUSE_BUTTON_LEFT,
            );
            let up = CGEventCreateMouseEvent(
                ptr::null(),
                K_CG_EVENT_LEFT_MOUSE_UP,
                pt,
                K_CG_MOUSE_BUTTON_LEFT,
            );
            if !down.is_null() {
                CGEventPost(K_CG_HID_EVENT_TAP, down);
                CFRelease(down);
            }
            thread::sleep(Duration::from_millis(50));
            if !up.is_null() {
                CGEventPost(K_CG_HID_EVENT_TAP, up);
                CFRelease(up);
            }
        }
    }

    fn send_key(keycode: u16, flags: u64) {
        // SAFETY: CoreGraphics keyboard event creation and posting with valid tap and keycode.
        unsafe {
            let down = CGEventCreateKeyboardEvent(ptr::null(), keycode, true);
            let up = CGEventCreateKeyboardEvent(ptr::null(), keycode, false);
            if !down.is_null() {
                CGEventSetFlags(down, flags);
                CGEventPost(K_CG_HID_EVENT_TAP, down);
                CFRelease(down);
            }
            thread::sleep(Duration::from_millis(30));
            if !up.is_null() {
                CGEventSetFlags(up, flags);
                CGEventPost(K_CG_HID_EVENT_TAP, up);
                CFRelease(up);
            }
        }
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: CFTypeRef);
        fn CFRetain(cf: CFTypeRef) -> CFTypeRef;
        fn CFGetTypeID(cf: CFTypeRef) -> CFTypeID;
        fn CFStringGetTypeID() -> CFTypeID;
        fn CFArrayGetTypeID() -> CFTypeID;
        fn CFStringCreateWithBytes(
            alloc: CFTypeRef,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: u32,
            is_external_representation: bool,
        ) -> CFStringRef;
        fn CFStringGetLength(the_string: CFStringRef) -> CFIndex;
        fn CFStringGetMaximumSizeForEncoding(length: CFIndex, encoding: u32) -> CFIndex;
        fn CFStringGetCString(
            the_string: CFStringRef,
            buffer: *mut u8,
            buffer_size: CFIndex,
            encoding: u32,
        ) -> bool;
        fn CFArrayGetCount(the_array: CFArrayRef) -> CFIndex;
        fn CFArrayGetValueAtIndex(the_array: CFArrayRef, idx: CFIndex) -> CFTypeRef;
        fn CFDictionaryGetValue(the_dict: CFTypeRef, key: CFTypeRef) -> CFTypeRef;
        fn CFBooleanGetTypeID() -> CFTypeID;
        fn CFBooleanGetValue(boolean: CFTypeRef) -> bool;
    }

    pub fn is_screen_locked() -> bool {
        // SAFETY: `CGSessionCopyCurrentDictionary` returns a +1 retained CFDictionaryRef or null.
        let Some(dict) = CfOwned::from_owned(unsafe { CGSessionCopyCurrentDictionary() }) else {
            return false;
        };
        let Some(key) = cf_string("CGSSessionScreenIsLocked") else {
            return false;
        };
        // SAFETY: `dict` and `key` are valid non-null CF references; type ID is checked before reading boolean.
        unsafe {
            let val = CFDictionaryGetValue(dict.as_ptr(), key.as_ptr());
            !val.is_null() && CFGetTypeID(val) == CFBooleanGetTypeID() && CFBooleanGetValue(val)
        }
    }

    struct CfOwned(CFTypeRef);

    impl CfOwned {
        fn from_owned(ptr: CFTypeRef) -> Option<Self> {
            if ptr.is_null() { None } else { Some(Self(ptr)) }
        }

        fn from_retained(ptr: CFTypeRef) -> Option<Self> {
            if ptr.is_null() {
                None
            } else {
                // SAFETY: `ptr` is a valid non-null CoreFoundation object borrowed from an array.
                unsafe { CFRetain(ptr) };
                Some(Self(ptr))
            }
        }

        fn as_ptr(&self) -> CFTypeRef {
            self.0
        }
    }

    impl Drop for CfOwned {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` is an owned CoreFoundation reference with refcount >= 1.
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_string(s: &str) -> Option<CfOwned> {
        let len = CFIndex::try_from(s.len()).ok()?;
        // SAFETY: `s.as_ptr()` is valid UTF-8 for `len` bytes.
        let raw = unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                s.as_ptr(),
                len,
                K_CF_STRING_ENCODING_UTF8,
                false,
            )
        };
        CfOwned::from_owned(raw)
    }

    fn cf_to_rust_string(cf: CFTypeRef) -> Option<String> {
        if cf.is_null() {
            return None;
        }
        // SAFETY: `cf` is non-null; type ID is checked before calling CFString APIs.
        unsafe {
            if CFGetTypeID(cf) != CFStringGetTypeID() {
                return None;
            }
            let len = CFStringGetLength(cf);
            let max_size = CFStringGetMaximumSizeForEncoding(len, K_CF_STRING_ENCODING_UTF8) + 1;
            let cap = usize::try_from(max_size).ok()?;
            let mut buf = vec![0u8; cap];
            if !CFStringGetCString(cf, buf.as_mut_ptr(), max_size, K_CF_STRING_ENCODING_UTF8) {
                return None;
            }
            let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            String::from_utf8(buf[..nul].to_vec()).ok()
        }
    }

    fn copy_attr(elem: AXUIElementRef, attr: &str) -> Result<CfOwned, AXError> {
        let key = cf_string(attr).ok_or(-25200)?;
        let mut out: CFTypeRef = ptr::null();
        // SAFETY: `elem` and `key` are valid non-null CF references; `out` receives a +1 retained ref on success.
        let err = unsafe { AXUIElementCopyAttributeValue(elem, key.as_ptr(), &mut out) };
        if err != K_AX_ERROR_SUCCESS {
            return Err(err);
        }
        CfOwned::from_owned(out).ok_or(-25212)
    }

    fn attr_string(elem: AXUIElementRef, attr: &str) -> Option<String> {
        let val = copy_attr(elem, attr).ok()?;
        cf_to_rust_string(val.as_ptr())
    }

    fn attr_children(elem: AXUIElementRef, attr: &str) -> Vec<CfOwned> {
        let Ok(arr) = copy_attr(elem, attr) else {
            return Vec::new();
        };
        // SAFETY: `arr` is owned and non-null; we verify it is a CFArray before indexing.
        unsafe {
            if CFGetTypeID(arr.as_ptr()) != CFArrayGetTypeID() {
                return Vec::new();
            }
            let count = CFArrayGetCount(arr.as_ptr());
            let mut items = Vec::new();
            for i in 0..count {
                let ptr = CFArrayGetValueAtIndex(arr.as_ptr(), i);
                if let Some(owned) = CfOwned::from_retained(ptr) {
                    items.push(owned);
                }
            }
            items
        }
    }

    fn press(elem: AXUIElementRef) -> Result<(), AXError> {
        let action = cf_string("AXPress").ok_or(-25200)?;
        // SAFETY: `elem` and `action` are valid non-null CF references.
        let err = unsafe { AXUIElementPerformAction(elem, action.as_ptr()) };
        if err == K_AX_ERROR_SUCCESS {
            Ok(())
        } else {
            Err(err)
        }
    }

    pub fn is_trusted() -> bool {
        // SAFETY: `AXIsProcessTrusted` takes no arguments and is thread-safe.
        unsafe { AXIsProcessTrusted() }
    }

    fn find_menu_item_by_title<'a>(
        items: &'a [CfOwned],
        matcher: impl Fn(&str) -> bool,
    ) -> Option<&'a CfOwned> {
        items
            .iter()
            .find(|item| attr_string(item.as_ptr(), "AXTitle").is_some_and(|title| matcher(&title)))
    }

    fn collect_titles(items: &[CfOwned]) -> Vec<String> {
        items
            .iter()
            .filter_map(|i| attr_string(i.as_ptr(), "AXTitle"))
            .filter(|t| !t.is_empty())
            .collect()
    }

    pub fn click_start_bridge_menu(pid: i32) -> Result<(), String> {
        if !is_trusted() {
            return Err(
                "AXIsProcessTrusted() is false; enable SynthVServer in Privacy & Security > Device Control and Data Access".to_owned(),
            );
        }
        // SAFETY: `AXUIElementCreateApplication` returns a +1 retained AXUIElementRef for `pid`.
        let app = CfOwned::from_owned(unsafe { AXUIElementCreateApplication(pid) })
            .ok_or_else(|| format!("failed to create AXUIElement for pid {pid}"))?;

        let menu_bar = copy_attr(app.as_ptr(), "AXMenuBar")
            .map_err(|e| format!("failed to read AXMenuBar from SynthV (AXError={e})"))?;
        let top_items = attr_children(menu_bar.as_ptr(), "AXChildren");

        let scripts_bar_item =
            find_menu_item_by_title(&top_items, |t| t == "Scripts" || t == "スクリプト")
                .ok_or_else(|| {
                    format!(
                        "Scripts menu not found; visible menu bar items: {:?}",
                        collect_titles(&top_items)
                    )
                })?;

        let scripts_menus = attr_children(scripts_bar_item.as_ptr(), "AXChildren");
        let scripts_menu = scripts_menus
            .first()
            .ok_or_else(|| "Scripts menu has no dropdown AXMenu".to_owned())?;

        let mut script_items = attr_children(scripts_menu.as_ptr(), "AXChildren");
        if let Some(rescan) = find_menu_item_by_title(&script_items, |t| {
            t.contains("Rescan") || t.contains("再読み込み") || t.contains("再スキャン")
        }) {
            let _ = press(rescan.as_ptr());
            thread::sleep(Duration::from_millis(600));
            // Re-fetch AXMenuBar -> Scripts -> AXMenu after rescan because JUCE rebuilds the menu.
            if let Ok(fresh_bar) = copy_attr(app.as_ptr(), "AXMenuBar") {
                let fresh_top = attr_children(fresh_bar.as_ptr(), "AXChildren");
                if let Some(fresh_scripts) =
                    find_menu_item_by_title(&fresh_top, |t| t == "Scripts" || t == "スクリプト")
                {
                    let fresh_menus = attr_children(fresh_scripts.as_ptr(), "AXChildren");
                    if let Some(fresh_menu) = fresh_menus.first() {
                        script_items = attr_children(fresh_menu.as_ptr(), "AXChildren");
                    }
                }
            }
        }
        let cat_item = find_menu_item_by_title(&script_items, |t| t == "SynthV Server");

        let cat_item = cat_item.ok_or_else(|| {
            format!(
                "'SynthV Server' submenu not found under Scripts; visible items: {:?}",
                collect_titles(&script_items)
            )
        })?;

        let submenus = attr_children(cat_item.as_ptr(), "AXChildren");
        let submenu = submenus
            .first()
            .ok_or_else(|| "'SynthV Server' item has no submenu".to_owned())?;
        let sub_items = attr_children(submenu.as_ptr(), "AXChildren");
        let start_item =
            find_menu_item_by_title(&sub_items, |t| t == "Start Bridge").ok_or_else(|| {
                format!(
                    "'Start Bridge' not found under SynthV Server; visible items: {:?}",
                    collect_titles(&sub_items)
                )
            })?;

        press(start_item.as_ptr())
            .map_err(|e| format!("AXPress on 'Start Bridge' failed (AXError={e})"))
    }

    pub fn open_svp_file(pid: i32, path: &std::path::Path) -> Result<(), String> {
        if !is_trusted() {
            return Err(
                "AXIsProcessTrusted() is false; enable SynthVServer in Privacy & Security > Accessibility".to_owned(),
            );
        }
        if is_screen_locked() {
            return Err(
                "macOS screen is locked (CGSSessionScreenIsLocked=true); unlock the GUI session to open .svp files".to_owned(),
            );
        }
        // SAFETY: `AXUIElementCreateApplication` returns a +1 retained AXUIElementRef for `pid`.
        let app = CfOwned::from_owned(unsafe { AXUIElementCreateApplication(pid) })
            .ok_or_else(|| format!("failed to create AXUIElement for pid {pid}"))?;

        // Close any leftover modal dialog after bringing Synthesizer V Studio 2 Pro to front.
        let has_modal = attr_children(app.as_ptr(), "AXWindows").iter().any(|win| {
            !attr_string(win.as_ptr(), "AXTitle")
                .unwrap_or_default()
                .contains("Synthesizer V Studio")
        });
        if has_modal {
            let _ = std::process::Command::new("open")
                .args(["-a", "Synthesizer V Studio 2 Pro"])
                .status();
            thread::sleep(Duration::from_millis(300));
            for win in attr_children(app.as_ptr(), "AXWindows") {
                let wt = attr_string(win.as_ptr(), "AXTitle").unwrap_or_default();
                if !wt.contains("Synthesizer V Studio") {
                    send_key(53, 0);
                    thread::sleep(Duration::from_millis(300));
                }
            }
        }

        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let status = std::process::Command::new("open")
            .args(["-a", "Synthesizer V Studio 2 Pro"])
            .arg(&canonical)
            .status()
            .map_err(|e| format!("failed to invoke `open`: {e}"))?;
        if !status.success() {
            return Err(format!("`open -a` exited with {status}"));
        }
        thread::sleep(Duration::from_millis(800));

        // Handle modal dialogs after `open -a` (e.g. "Import Project" or "Save changes?").
        for _ in 0..3 {
            let mut handled = false;
            for win in attr_children(app.as_ptr(), "AXWindows") {
                let wt = attr_string(win.as_ptr(), "AXTitle").unwrap_or_default();
                if wt.contains("Synthesizer V Studio") {
                    continue;
                }
                let mut btns = Vec::new();
                collect_buttons(win.as_ptr(), 0, &mut btns);
                tracing::info!(
                    dialog = %wt,
                    button_count = btns.len(),
                    "modal dialog after open -a"
                );
                if wt.contains("インポート") || wt.contains("Import") {
                    // JUCE "Import Project" dialog: confirm default action with Return.
                    send_key(36, 0);
                    handled = true;
                    thread::sleep(Duration::from_millis(800));
                    break;
                }
                if let Some((_, elem)) = btns.iter().find(|(t, _)| {
                    t.contains("保存しない")
                        || t.contains("いいえ")
                        || t.contains("Don't Save")
                        || t == "No"
                }) {
                    let _ = press(elem.as_ptr());
                    handled = true;
                    thread::sleep(Duration::from_millis(800));
                    break;
                }
                if btns.len() == 3 {
                    // JUCE 3-button unsaved-changes dialog: [Save, Don't Save, Cancel].
                    let _ = press(btns[1].1.as_ptr());
                    handled = true;
                    thread::sleep(Duration::from_millis(800));
                    break;
                }
            }
            if !handled {
                break;
            }
        }

        Ok(())
    }

    pub fn click_export_to_files_button(
        pid: i32,
        export_dir: &std::path::Path,
        stem: &str,
    ) -> Result<(), String> {
        if !is_trusted() {
            return Err(
                "AXIsProcessTrusted() is false; enable SynthVServer in Privacy & Security > Accessibility".to_owned(),
            );
        }
        if is_screen_locked() {
            return Err(
                "macOS screen is locked (CGSSessionScreenIsLocked=true); unlock the GUI session to export WAV".to_owned(),
            );
        }
        // SAFETY: `AXUIElementCreateApplication` returns a +1 retained AXUIElementRef for `pid`.
        let app = CfOwned::from_owned(unsafe { AXUIElementCreateApplication(pid) })
            .ok_or_else(|| format!("failed to create AXUIElement for pid {pid}"))?;

        // Bring Synthesizer V Studio 2 Pro to front.
        let _ = std::process::Command::new("open")
            .args(["-a", "Synthesizer V Studio 2 Pro"])
            .status();
        thread::sleep(Duration::from_millis(300));

        // Dismiss any leftover modal dialog with Escape (keycode 53).
        for win in attr_children(app.as_ptr(), "AXWindows") {
            let wt = attr_string(win.as_ptr(), "AXTitle").unwrap_or_default();
            if !wt.contains("Synthesizer V Studio") {
                tracing::info!(leftover_modal = %wt, "dismissing leftover modal");
                send_key(53, 0);
                thread::sleep(Duration::from_millis(300));
            }
        }

        // Ensure the Render Panel is open via View > Render Panel (表示 > レンダリングパネル),
        // checking AXMenuItemMarkChar first so we do not toggle it closed if already open.
        if let Ok(menu_bar) = copy_attr(app.as_ptr(), "AXMenuBar") {
            let top_items = attr_children(menu_bar.as_ptr(), "AXChildren");
            if let Some(view_item) =
                find_menu_item_by_title(&top_items, |t| t == "View" || t == "表示")
                && let Some(view_menu) = attr_children(view_item.as_ptr(), "AXChildren").first()
            {
                let view_children = attr_children(view_menu.as_ptr(), "AXChildren");
                let panel_states: Vec<(String, String)> = view_children
                    .iter()
                    .filter_map(|item| {
                        let title = attr_string(item.as_ptr(), "AXTitle")?;
                        if title.contains("Panel") || title.contains("パネル") {
                            let mark = attr_string(item.as_ptr(), "AXMenuItemMarkChar")
                                .unwrap_or_default();
                            Some((title, mark))
                        } else {
                            None
                        }
                    })
                    .collect();
                tracing::info!(?panel_states, "View menu panel mark states");
                // Close any other checked side panels so Render Panel exclusively occupies the right pane.
                for item in &view_children {
                    if let Some(title) = attr_string(item.as_ptr(), "AXTitle") {
                        let is_other_panel = (title.contains("Panel") || title.contains("パネル"))
                            && !title.contains("Render Panel")
                            && !title.contains("レンダリングパネル")
                            && !title.contains("Side Panel")
                            && !title.contains("サイドパネル");
                        let mark =
                            attr_string(item.as_ptr(), "AXMenuItemMarkChar").unwrap_or_default();
                        if is_other_panel && !mark.is_empty() {
                            let r = press(item.as_ptr());
                            tracing::info!(panel = %title, result = ?r, "closed other panel");
                            thread::sleep(Duration::from_millis(300));
                        }
                    }
                }
                if let Some(render_item) = find_menu_item_by_title(&view_children, |t| {
                    t.contains("Render Panel") || t.contains("レンダリングパネル")
                }) {
                    let mark =
                        attr_string(render_item.as_ptr(), "AXMenuItemMarkChar").unwrap_or_default();
                    if mark.is_empty() {
                        let r = press(render_item.as_ptr());
                        tracing::info!(result = ?r, "pressed View > Render Panel");
                        thread::sleep(Duration::from_millis(700));
                    }
                }
            }
        }

        let windows = attr_children(app.as_ptr(), "AXWindows");
        // First try native AXButton lookup in case JUCE exposes it.
        for win in &windows {
            if let Some(btn) = find_export_button(win.as_ptr(), 0) {
                return press(btn.as_ptr())
                    .map_err(|e| format!("AXPress on Export button failed (AXError={e})"));
            }
        }

        let main_win = windows.iter().find(|w| {
            attr_string(w.as_ptr(), "AXTitle").is_some_and(|t| t.contains("Synthesizer V Studio"))
        });
        let Some(main_win) = main_win else {
            return Err(format!(
                "main Synthesizer V Studio window not found among {} windows",
                windows.len()
            ));
        };
        let pos = attr_point(main_win.as_ptr(), "AXPosition")
            .ok_or_else(|| "failed to read main window AXPosition".to_owned())?;
        let sz = attr_size(main_win.as_ptr(), "AXSize")
            .ok_or_else(|| "failed to read main window AXSize".to_owned())?;

        // Right launch bar is 48px wide; Render Panel default width is 240px (center at -168px).
        // The "Export to Files" button sits at ~320px from the top of the main window.
        let click_x = pos.x + sz.width - 168.0;
        let mut triggered = false;

        for (idx, offset_from_top) in [320.0_f64, 305.0, 335.0].into_iter().enumerate() {
            if offset_from_top > sz.height - 20.0 {
                continue;
            }
            let click_y = pos.y + offset_from_top;
            tracing::debug!(
                offset_from_top,
                click_x,
                click_y,
                "clicking Render Panel Export to Files"
            );
            click_point(click_x, click_y);

            // Give the primary candidate extra time so longer projects start writing before fallback clicks.
            let poll_rounds = if idx == 0 { 10 } else { 5 };
            for _ in 0..poll_rounds {
                thread::sleep(Duration::from_millis(200));
                let after_windows = attr_children(app.as_ptr(), "AXWindows");
                if after_windows.len() > windows.len() {
                    let titles: Vec<String> = after_windows
                        .iter()
                        .filter_map(|w| attr_string(w.as_ptr(), "AXTitle"))
                        .collect();
                    tracing::info!(offset_from_top, modal_titles = ?titles, "modal after Render Panel click");
                    if titles
                        .iter()
                        .any(|t| t.contains("上書き") || t.contains("Overwrite"))
                    {
                        send_key(36, 0);
                        triggered = true;
                        break;
                    }
                    send_key(53, 0);
                    thread::sleep(Duration::from_millis(200));
                    break;
                }
                if has_matching_wav(export_dir, stem) {
                    tracing::info!(offset_from_top, "WAV export triggered");
                    triggered = true;
                    break;
                }
            }
            if triggered {
                break;
            }
        }

        if !triggered {
            return Err(format!(
                "Export to Files button did not trigger WAV output for '{stem}' in {} (window size {}x{})",
                export_dir.display(),
                sz.width,
                sz.height
            ));
        }

        Ok(())
    }

    fn has_matching_wav(export_dir: &std::path::Path, stem: &str) -> bool {
        let Ok(entries) = std::fs::read_dir(export_dir) else {
            return false;
        };
        entries.flatten().any(|entry| {
            entry
                .path()
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| crate::export::matches_export_stem(name, stem))
        })
    }

    fn collect_buttons(elem: AXUIElementRef, depth: usize, out: &mut Vec<(String, CfOwned)>) {
        if depth > 8 || out.len() >= 20 {
            return;
        }
        let role = attr_string(elem, "AXRole").unwrap_or_default();
        if role == "AXButton" {
            let title = attr_string(elem, "AXTitle").unwrap_or_default();
            let desc = attr_string(elem, "AXDescription").unwrap_or_default();
            let label = if title.is_empty() { desc } else { title };
            if let Some(owned) = CfOwned::from_retained(elem) {
                out.push((label, owned));
            }
        }
        for child in attr_children(elem, "AXChildren") {
            collect_buttons(child.as_ptr(), depth + 1, out);
        }
    }

    fn find_export_button(elem: AXUIElementRef, depth: usize) -> Option<CfOwned> {
        if depth > 12 {
            return None;
        }
        let role = attr_string(elem, "AXRole").unwrap_or_default();
        if role == "AXButton" {
            let title = attr_string(elem, "AXTitle").unwrap_or_default();
            let desc = attr_string(elem, "AXDescription").unwrap_or_default();
            let label = if title.is_empty() { desc } else { title };
            if label.contains("Export to Files")
                || label.contains("ファイルへ書き出し")
                || label.contains("Bounce to Files")
            {
                return CfOwned::from_retained(elem);
            }
        }
        for child in attr_children(elem, "AXChildren") {
            if let Some(found) = find_export_button(child.as_ptr(), depth + 1) {
                return Some(found);
            }
        }
        None
    }
}
