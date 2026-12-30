//! What is at one point of the screen, what is like it, and how a watched thing is doing.
use super::*;
use crate::types::{SeenAt, WatchSample};
use windows::Win32::Foundation::POINT;
use windows::Win32::System::Com::{CLSCTX_ALL, SAFEARRAY};
use windows::Win32::System::Ole::{SafeArrayAccessData, SafeArrayDestroy, SafeArrayGetUBound, SafeArrayUnaccessData};
use windows::Win32::UI::Accessibility::{
    IUIAutomationRangeValuePattern, IUIAutomationTextRange, TextUnit_Paragraph, TextUnit_Word,
    UIA_ProgressBarControlTypeId, UIA_RangeValuePatternId,
};
use windows::Win32::UI::Shell::{IShellWindows, IWebBrowserApp, ShellWindows};
use windows::Win32::UI::WindowsAndMessaging::{GetAncestor, IsWindow, WindowFromPoint, GA_ROOT};

/// Something that is watched until it is finished.
pub(super) struct Watched {
    window: isize,
    at: (i32, i32),
    thing: Option<IUIAutomationElement>,
}

const MOST_TEXTS: i32 = 40;

fn window_at_point(x: i32, y: i32) -> HWND {
    unsafe { GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT) }
}

fn rect_of(elem: &IUIAutomationElement) -> Rect {
    let r = unsafe { elem.CachedBoundingRectangle() }.unwrap_or_default();
    Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

fn name_of(elem: &IUIAutomationElement) -> String {
    unsafe { elem.CachedName() }.map(|n| n.to_string().trim().to_string()).unwrap_or_default()
}

fn kind_of(elem: &IUIAutomationElement) -> i32 {
    unsafe { elem.CachedControlType() }.map(|t| t.0).unwrap_or_default()
}

/// The lines a piece of text covers.
fn rects_of(range: &IUIAutomationTextRange) -> Vec<Rect> {
    unsafe {
        let Ok(array) = range.GetBoundingRectangles() else { return Vec::new() };
        if array.is_null() {
            return Vec::new();
        }
        let array: *const SAFEARRAY = array;
        let mut out = Vec::new();
        let mut data: *mut core::ffi::c_void = std::ptr::null_mut();
        if let Ok(last) = SafeArrayGetUBound(array, 1)
            && SafeArrayAccessData(array, &mut data).is_ok()
        {
            let numbers = std::slice::from_raw_parts(data as *const f64, (last + 1).max(0) as usize);
            for r in numbers.chunks_exact(4) {
                let (l, t) = (r[0] as i32, r[1] as i32);
                out.push(Rect { left: l, top: t, right: l + r[2] as i32, bottom: t + r[3] as i32 });
            }
            let _ = SafeArrayUnaccessData(array);
        }
        let _ = SafeArrayDestroy(array);
        out
    }
}

/// From 0 to 100, for a progress bar.
fn percent_of(elem: &IUIAutomationElement) -> Option<f64> {
    if kind_of(elem) != UIA_ProgressBarControlTypeId.0 {
        return None;
    }
    unsafe {
        let range: IUIAutomationRangeValuePattern = elem.GetCurrentPattern(UIA_RangeValuePatternId).ok()?.cast().ok()?;
        let (low, high, now) = (range.CurrentMinimum().ok()?, range.CurrentMaximum().ok()?, range.CurrentValue().ok()?);
        (high > low).then(|| ((now - low) / (high - low) * 100.).clamp(0., 100.))
    }
}

/// `file:///C:/My%20files` as a path.
fn path_from_url(url: &str) -> Option<String> {
    let rest = url.strip_prefix("file:///")?;
    let (mut bytes, mut chars) = (Vec::new(), rest.bytes());
    while let Some(b) = chars.next() {
        let hex = |b: Option<u8>| (b? as char).to_digit(16);
        bytes.push(if b == b'%' { (hex(chars.next())? * 16 + hex(chars.next())?) as u8 } else { b });
    }
    String::from_utf8(bytes).ok().map(|p| p.replace('/', "\\"))
}

impl Backend {
    /// The folder a File Explorer window shows.
    fn folder_of(&self, window: &WindowInfo) -> Option<String> {
        if window.class_name != "CabinetWClass" {
            return None;
        }
        unsafe {
            let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL).ok()?;
            let mut best: Option<(bool, String)> = None;
            for i in 0..shell.Count().ok()?.min(40) {
                let Ok(item) = shell.Item(&windows::core::VARIANT::from(i)) else { continue };
                let Ok(tab) = item.cast::<IWebBrowserApp>() else { continue };
                if tab.HWND().map_or(true, |h| h.0 != window.hwnd) {
                    continue;
                }
                let Some(path) = tab.LocationURL().ok().and_then(|u| path_from_url(&u.to_string())) else { continue };
                // Several tabs share a window. The title names the one in front.
                let name = tab.LocationName().map(|n| n.to_string()).unwrap_or_default();
                let front = !name.is_empty() && window.title.starts_with(&name);
                if best.as_ref().is_none_or(|(was, _)| front && !was) {
                    best = Some((front, path));
                }
            }
            best.map(|(_, path)| path)
        }
    }

    pub fn folder_of_window(&self, hwnd: isize) -> Result<Option<String>> {
        Ok(self.folder_of(&window_info_from_hwnd(HWND(hwnd as *mut core::ffi::c_void), false)))
    }

    /// The nearest thing with a name or value at a point, the word there, and the texts around it.
    pub fn look_at(&mut self, (x, y): (i32, i32)) -> Result<SeenAt> {
        let start = Instant::now();
        let h = window_at_point(x, y);
        let window = window_info_from_hwnd(h, false);
        let mut seen = SeenAt { window: window.clone(), ..Default::default() };
        if h.0.is_null() || is_self_window(&window) || is_zero_uia_gpu_process(&window.process_name) {
            return Ok(seen);
        }
        if self.woken_hwnds.insert(window.hwnd) {
            wake_chromium_accessibility(h, &window.class_name, &window.process_name);
            if window.class_name.contains("Chrome_WidgetWin") {
                std::thread::sleep(std::time::Duration::from_millis(90));
            }
        }
        seen.folder = self.folder_of(&window);
        let late = |ms: u128| start.elapsed().as_millis() > ms;
        unsafe {
            let point = POINT { x, y };
            let first = self.automation.ElementFromPointBuildCache(point, &self.cache_req).context("Nothing is there")?;
            let walker = self.automation.ControlViewWalker()?;
            let mut chain = vec![first];
            while chain.len() < 9 && !late(120) {
                let Ok(up) = walker.GetParentElementBuildCache(&chain[chain.len() - 1], &self.cache_req) else { break };
                chain.push(up);
            }
            let whole = window.rect.area().max(1);
            seen.percent = chain.iter().take(4).find_map(percent_of);
            for elem in &chain {
                let Some((node, rect)) = extract_node(elem, 1, &window.rect) else { continue };
                if node.is_protected {
                    seen.is_protected = true;
                    seen.rect = rect;
                    return Ok(seen);
                }
                if seen.rect.is_empty() {
                    (seen.role, seen.rect) = (node.role.clone(), rect);
                }
                let told = !node.name.is_empty() || node.value.is_some();
                if told && rect.area() * 5 < whole * 3 && !matches!(node.role.as_str(), "win" | "doc" | "pane") {
                    // The words inside a file, a link or a cell belong to that.
                    let better = matches!(node.role.as_str(), "item" | "link" | "btn" | "chk" | "rad" | "tab")
                        || node.role == "edit" && seen.folder.is_none();
                    if seen.name.is_empty() && seen.value.is_empty() || better {
                        (seen.role, seen.rect, seen.name) = (node.role.clone(), rect, node.name);
                        seen.value = node.value.unwrap_or_default();
                    }
                    if better {
                        break;
                    }
                }
            }
            for elem in &chain {
                if late(200) {
                    break;
                }
                let Some(text) = elem.GetCurrentPattern(UIA_TextPatternId).ok().and_then(|p| p.cast::<IUIAutomationTextPattern>().ok()) else { continue };
                if let Ok(ranges) = text.GetSelection() {
                    for i in 0..ranges.Length().unwrap_or(0).min(8) {
                        if let Ok(part) = ranges.GetElement(i).and_then(|r| r.GetText(20_000)) {
                            seen.selected += &part.to_string();
                        }
                    }
                }
                if let Ok(range) = text.RangeFromPoint(point)
                    && range.ExpandToEnclosingUnit(TextUnit_Word).is_ok()
                {
                    let there = |r: &Rect| x >= r.left - 4 && x <= r.right + 4 && y >= r.top - 4 && y <= r.bottom + 4;
                    // Outside of all words the nearest one is given, which is not what is meant.
                    if let Some(rect) = rects_of(&range).into_iter().find(there) {
                        seen.word = range.GetText(80)?.to_string().trim().to_string();
                        seen.word_rect = rect;
                        if range.ExpandToEnclosingUnit(TextUnit_Paragraph).is_ok() {
                            seen.line = range.GetText(700)?.to_string().trim().to_string();
                        }
                    }
                }
                break;
            }
            // A price stands beside its name, in the same card or row.
            for elem in chain.iter().skip(1).take(6) {
                let rect = rect_of(elem);
                if late(230) || rect.area() * 5 > whole * 2 {
                    break;
                }
                let texts = self.texts_in(elem).unwrap_or_default();
                if texts.len() >= 2 {
                    (seen.around, seen.around_rect) = (texts, rect);
                    break;
                }
            }
        }
        seen.selected = seen.selected.trim().to_string();
        Ok(seen)
    }

    /// The different short texts inside an element.
    fn texts_in(&self, elem: &IUIAutomationElement) -> Result<Vec<String>> {
        unsafe {
            let text = self.automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &windows::core::VARIANT::from(UIA_TextControlTypeId.0))?;
            let found = elem.FindAllBuildCache(TreeScope_Subtree, &text, &self.cache_req)?;
            let mut out: Vec<String> = Vec::new();
            for i in 0..found.Length()?.min(MOST_TEXTS) {
                let elem = found.GetElement(i)?;
                let mut name = name_of(&elem);
                if name.is_empty() {
                    name = get_cached_string(&elem, UIA_ValueValuePropertyId).unwrap_or_default();
                }
                let name: String = name.trim().chars().take(120).collect();
                if !name.is_empty() && !out.contains(&name) {
                    out.push(name);
                }
            }
            Ok(out)
        }
    }

    fn progress_bar_in(&self, elem: &IUIAutomationElement) -> Option<IUIAutomationElement> {
        unsafe {
            let bar = self.automation
                .CreatePropertyCondition(UIA_ControlTypePropertyId, &windows::core::VARIANT::from(UIA_ProgressBarControlTypeId.0))
                .ok()?;
            elem.FindFirstBuildCache(TreeScope_Subtree, &bar, &self.cache_req).ok()
        }
    }

    /// Remembers what is at a point, with its number for `watch_look`. A progress bar elsewhere in the
    /// window counts if there is nothing to follow at the point itself.
    pub fn watch_start(&mut self, (x, y): (i32, i32)) -> Result<(u64, WatchSample)> {
        let h = window_at_point(x, y);
        if h.0.is_null() {
            return Err(anyhow!("There is no window there"));
        }
        let info = window_info_from_hwnd(h, false);
        let mut thing = None;
        unsafe {
            if !is_zero_uia_gpu_process(&info.process_name)
                && let Ok(first) = self.automation.ElementFromPointBuildCache(POINT { x, y }, &self.cache_req)
            {
                let walker = self.automation.ControlViewWalker()?;
                let whole = info.rect.area().max(1);
                let mut elem = first.clone();
                for _ in 0..7 {
                    // Small windows are followed as a whole, so that no text in them is missed.
                    if rect_of(&elem).area() * 5 > whole * 3 && info.rect.area() > 400_000 {
                        break;
                    }
                    let bar = kind_of(&elem) == UIA_ProgressBarControlTypeId.0 || self.progress_bar_in(&elem).is_some();
                    let texts = self.texts_in(&elem).unwrap_or_default();
                    thing = Some(elem.clone());
                    if bar && !texts.is_empty() || texts.len() >= 2 {
                        break;
                    }
                    let Ok(up) = walker.GetParentElementBuildCache(&elem, &self.cache_req) else { break };
                    elem = up;
                }
                let follows = thing.as_ref().is_some_and(|t| {
                    self.progress_bar_in(t).is_some()
                        || self.texts_in(t).unwrap_or_default().iter().any(|text| text.contains('%'))
                });
                if !follows
                    && let Ok(root) = self.automation.ElementFromHandleBuildCache(h, &self.cache_req)
                    && let Some(bar) = self.progress_bar_in(&root)
                {
                    thing = Some(walker.GetParentElementBuildCache(&bar, &self.cache_req).unwrap_or(bar));
                }
            }
        }
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.watched.insert(id, Watched { window: h.0 as isize, at: (x, y), thing });
        let sample = self.watch_look(id)?;
        Ok((id, sample))
    }

    pub fn watch_look(&mut self, id: u64) -> Result<WatchSample> {
        let watched = self.watched.get_mut(&id).ok_or_else(|| anyhow!("This is not watched"))?;
        let (h, at) = (as_hwnd(watched.window), watched.at);
        let mut sample = WatchSample { window: watched.window, ..Default::default() };
        if !unsafe { IsWindow(h) }.as_bool() || !unsafe { IsWindowVisible(h) }.as_bool() {
            return Ok(sample);
        }
        let info = window_info_from_hwnd(h, false);
        sample.window_open = true;
        sample.minimized = info.is_minimized;
        sample.dialog = info.class_name == "#32770" || info.class_name == "OperationStatusWindow" || info.rect.area() < 400_000;
        sample.title = info.title;
        // A window that hangs would hold up everything else here.
        if let Some(elem) = watched.thing.clone() {
            if let Ok(now) = unsafe { elem.BuildUpdatedCache(&self.cache_req) } {
                watched.thing = Some(now.clone());
                sample.there = true;
                sample.rect = rect_of(&now);
                let bar = if kind_of(&now) == UIA_ProgressBarControlTypeId.0 { Some(now.clone()) } else { self.progress_bar_in(&now) };
                sample.has_bar = bar.is_some();
                sample.percent = bar.as_ref().and_then(percent_of);
                sample.texts = self.texts_in(&now).unwrap_or_default();
                let own = name_of(&now);
                if !own.is_empty() && !sample.texts.contains(&own) {
                    sample.texts.push(own.chars().take(120).collect());
                }
            }
        }
        let (x, y) = if sample.rect.is_empty() { at } else { sample.rect.center() };
        sample.uncovered = !sample.minimized && window_at_point(x, y) == h;
        Ok(sample)
    }

    pub fn watch_end(&mut self, id: u64) {
        self.watched.remove(&id);
    }

    /// The item, cell or field at a point and all of its kind around it, in their order. The first number
    /// says which one is at the point. Items out of sight have no place.
    pub fn things_like(&mut self, (x, y): (i32, i32)) -> Result<(usize, Vec<UiNode>)> {
        let h = window_at_point(x, y);
        let win_rect = window_info_from_hwnd(h, false).rect;
        unsafe {
            let first = self.automation.ElementFromPointBuildCache(POINT { x, y }, &self.cache_req)?;
            let walker = self.automation.ControlViewWalker()?;
            let mut own = first;
            // Up to the item: words and icons are inside it.
            for _ in 0..5 {
                let role = control_type_to_short_role(kind_of(&own));
                if role == "item" || role == "edit" && kind_of(&walker.GetParentElementBuildCache(&own, &self.cache_req)?) != UIA_ListItemControlTypeId.0 {
                    break;
                }
                own = walker.GetParentElementBuildCache(&own, &self.cache_req)?;
            }
            let kind = kind_of(&own);
            let role = control_type_to_short_role(kind);
            if !matches!(role, "item" | "edit") {
                return Err(anyhow!("There is no list item, cell or field there"));
            }
            let own_rect = rect_of(&own);
            let same = self.automation.CreatePropertyCondition(UIA_ControlTypePropertyId, &windows::core::VARIANT::from(kind))?;
            let mut group = own.clone();
            for _ in 0..4 {
                let Ok(up) = walker.GetParentElementBuildCache(&group, &self.cache_req) else { break };
                group = up;
                let found = group.FindAllBuildCache(TreeScope_Subtree, &same, &self.cache_req)?;
                let mut out = Vec::new();
                let mut at = None;
                for i in 0..found.Length()?.min(400) {
                    let elem = found.GetElement(i)?;
                    let rect = rect_of(&elem);
                    let shown = !rect.is_empty() && rect_intersects_viewport(&rect, &win_rect);
                    // Cells and fields go down their own column. Items of a list may stand in rows.
                    let column = (rect.left - own_rect.left).abs() <= 4;
                    if !column && (role == "edit" || kind == UIA_DataItemControlTypeId.0) {
                        continue;
                    }
                    if rect == own_rect {
                        at = Some(out.len());
                    }
                    let id = format!("t{}", out.len() + 1);
                    self.element_cache.insert(id.clone(), (elem.clone(), rect));
                    out.push(UiNode {
                        id,
                        role: role.into(),
                        name: name_of(&elem),
                        value: get_cached_string(&elem, UIA_ValueValuePropertyId).filter(|v| !v.is_empty()),
                        state: get_cached_bool(&elem, UIA_SelectionItemIsSelectedPropertyId).then(|| "selected".into()),
                        rect: if shown { rect } else { Rect::default() },
                        is_protected: get_cached_bool(&elem, UIA_IsPasswordPropertyId),
                        ..Default::default()
                    });
                }
                if let Some(at) = at.filter(|_| out.len() > 1) {
                    return Ok((at, out));
                }
            }
        }
        Err(anyhow!("There is nothing else like it there"))
    }
}

#[test]
fn folder_addresses_become_paths() {
    assert_eq!(path_from_url("file:///C:/My%20files/a").as_deref(), Some(r"C:\My files\a"));
    assert_eq!(path_from_url("https://x.com"), None);
    assert_eq!(path_from_url("file:///C:/a%2"), None);
}
