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

/// Searches the windows of the given PID for the `Export to Files` button and presses it.
///
/// # Errors
/// Returns a descriptive error string if Accessibility is not trusted or the button is not found.
pub fn click_export_to_files_button(pid: i32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        macos::click_export_to_files_button(pid)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = pid;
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
        let mut cat_item = find_menu_item_by_title(&script_items, |t| t == "SynthV Server");

        if cat_item.is_none() {
            if let Some(rescan) = find_menu_item_by_title(&script_items, |t| {
                t.contains("Rescan") || t.contains("再読み込み")
            }) {
                let _ = press(rescan.as_ptr());
                thread::sleep(Duration::from_millis(600));
                script_items = attr_children(scripts_menu.as_ptr(), "AXChildren");
                cat_item = find_menu_item_by_title(&script_items, |t| t == "SynthV Server");
            }
        }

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

    pub fn click_export_to_files_button(pid: i32) -> Result<(), String> {
        if !is_trusted() {
            return Err(
                "AXIsProcessTrusted() is false; enable SynthVServer in Privacy & Security > Device Control and Data Access".to_owned(),
            );
        }
        // SAFETY: `AXUIElementCreateApplication` returns a +1 retained AXUIElementRef for `pid`.
        let app = CfOwned::from_owned(unsafe { AXUIElementCreateApplication(pid) })
            .ok_or_else(|| format!("failed to create AXUIElement for pid {pid}"))?;

        let windows = attr_children(app.as_ptr(), "AXWindows");
        let mut seen_buttons = Vec::new();
        for win in &windows {
            if let Some(btn) = find_export_button(win.as_ptr(), 0, &mut seen_buttons) {
                return press(btn.as_ptr())
                    .map_err(|e| format!("AXPress on Export button failed (AXError={e})"));
            }
        }
        Err(format!(
            "Export to Files button not found in {} SynthV windows (seen buttons: {:?})",
            windows.len(),
            seen_buttons
        ))
    }

    fn find_export_button(
        elem: AXUIElementRef,
        depth: usize,
        seen_buttons: &mut Vec<String>,
    ) -> Option<CfOwned> {
        if depth > 12 {
            return None;
        }
        let role = attr_string(elem, "AXRole").unwrap_or_default();
        if role == "AXButton" {
            let title = attr_string(elem, "AXTitle").unwrap_or_default();
            let desc = attr_string(elem, "AXDescription").unwrap_or_default();
            let label = if title.is_empty() { desc } else { title };
            if !label.is_empty() && seen_buttons.len() < 40 {
                seen_buttons.push(label.clone());
            }
            if label.contains("Export to Files")
                || label.contains("ファイルへ書き出し")
                || label.contains("Bounce to Files")
            {
                return CfOwned::from_retained(elem);
            }
        }
        for child in attr_children(elem, "AXChildren") {
            if let Some(found) = find_export_button(child.as_ptr(), depth + 1, seen_buttons) {
                return Some(found);
            }
        }
        None
    }
}
