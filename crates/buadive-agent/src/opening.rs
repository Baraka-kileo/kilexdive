//! Keeps one window and one tab for one thing: what is already open is used, and a window the job
//! works in is made large. All of it is decided here, in plain code. The AI is not asked.
use buadive_cursor::WindowShape;
use buadive_uia::{UiNode, WindowInfo};
use parking_lot::Mutex;
use std::collections::HashSet;

/// The tab the app opened or went to last, which its next page may use. It is known by its address: titles
/// change while a page loads.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct OwnTab {
    pub window: isize,
    /// The address that was asked for.
    pub url: String,
    /// The address it had when it was last read.
    pub seen: Option<String>,
    /// The app went on from there with a link or Enter, so only the site is sure.
    pub followed: bool,
    /// Opened for an earlier request.
    pub earlier: bool,
    /// It was there already, so what it shows may be wanted.
    pub theirs: bool,
}

impl OwnTab {
    /// Whether the page with this address is the one in the app's own tab.
    pub fn shows(&self, address: &str) -> bool {
        same_address(&self.url, address)
            || self.seen.as_ref().is_some_and(|seen| same_address(seen, address))
            || self.followed && site(&self.url) == site(address)
    }

    /// A tab that was there already.
    pub fn found(window: isize, url: String) -> Self {
        Self { window, url, seen: None, followed: false, earlier: false, theirs: true }
    }

    /// Whether the next page may take its place.
    pub fn may_go_to(&self, next: &str, words: &str) -> bool {
        if self.theirs {
            passes(&self.url, next)
        } else if self.earlier {
            site(&self.url) == site(next) || is_search_page(&self.url)
        } else {
            may_replace(&self.url, next, words)
        }
    }
}

/// The same page. Sites add their own parts to the end of an address, which do not count.
fn same_address(asked: &str, now: &str) -> bool {
    let (asked, now) = (decoded(&normal_url(asked)), decoded(&normal_url(now)));
    let part = |s: &str| s.split_once('?').map_or((s.to_owned(), String::new()), |(a, b)| (a.to_owned(), b.to_owned()));
    let ((page, query), (page_now, query_now)) = (part(&asked), part(&now));
    let has: HashSet<&str> = query_now.split('&').collect();
    page == page_now && query.split('&').filter(|q| !q.is_empty()).all(|q| has.contains(q))
}

/// Whether the page `next` may replace `now` in any tab: both are on one site, and `now` is only its front
/// page or a list of results. A video, a document or a mail is kept.
pub(crate) fn passes(now: &str, next: &str) -> bool {
    let page = decoded(&normal_url(now));
    let (path, query) = page.split_once('?').unwrap_or((&page, ""));
    let found = |of: &str| path.split('/').skip(1).any(|part| part == of);
    site(now) == site(next) && !always_new(now)
        && (page == site(now) || found("results") || found("search")
            || query.split('&').any(|q| ["q=", "k=", "query=", "search_query=", "search="].iter().any(|key| q.starts_with(key))))
}

/// The user said to stay in the tab.
pub(crate) fn asks_same_tab(words: &str) -> bool {
    let low = words.to_lowercase();
    ["same tab", "this tab", "current tab", "that tab", "without a new tab", "without opening a new tab", "not a new tab", "no new tab", "not open a new tab",
        "don't open a new tab", "do not open another tab", "don't open another tab", "tab hiyo", "tab hii"].iter().any(|p| low.contains(p))
}

/// A list of web results.
pub(crate) fn is_search_page(url: &str) -> bool {
    let page = normal_url(url);
    let site = site(url);
    let name = site.split('.').next().unwrap_or("");
    page[site.len()..].starts_with("/search") && matches!(name, "google" | "bing")
        || site.ends_with("duckduckgo.com") && page.contains("q=")
}

/// A page or file the app opened, and the window it was in then.
#[derive(Debug, Clone)]
pub(crate) struct Opened {
    pub at: String,
    pub window: isize,
    pub title: String,
}

#[derive(Default)]
struct Job {
    words: String,
    plan: u32,
    /// The plan that opened a page last, and that page.
    page_plan: Option<(u32, String)>,
    several: bool,
    /// Windows already thought about. Each gets one chance, so a size the user sets stays.
    seen: HashSet<isize>,
    /// Windows the user or the AI put somewhere.
    placed: HashSet<isize>,
    own: Option<OwnTab>,
}

#[derive(Default)]
struct State {
    job: Option<Job>,
    opened: Vec<Opened>,
}

static STATE: Mutex<State> = Mutex::new(State { job: None, opened: Vec::new() });
const MOST_OPENED: usize = 40;

fn job<T>(f: impl FnOnce(&mut Job) -> T) -> T {
    f(STATE.lock().job.get_or_insert_with(Job::default))
}

pub(crate) fn new_job() {
    let mut state = STATE.lock();
    let own = state.job.take().and_then(|j| j.own).map(|own| OwnTab { earlier: true, followed: false, ..own });
    state.job = Some(Job { own, ..Default::default() });
}

/// The user's request as it is now, and that the AI is about to be asked for a new plan.
pub(crate) fn heard(words: &str, new_plan: bool) {
    job(|j| {
        j.words = words.to_lowercase();
        j.plan += u32::from(new_plan);
    });
}

pub(crate) fn words() -> String {
    job(|j| j.words.clone())
}

/// Called for every page the job opens. True when the job wants several pages next to each other in tabs.
pub(crate) fn several_pages(url: &str) -> bool {
    job(|j| {
        let before = j.page_plan.replace((j.plan, url.to_owned()));
        // The front page of a site is only the way to the next page there.
        if before.as_ref().is_some_and(|(_, before)| normal_url(before) == site(url)) {
            return false;
        }
        j.several |= asks_several(&j.words)
            || before.is_some_and(|(plan, before)| plan == j.plan && normal_url(&before) != normal_url(url));
        j.several
    })
}

/// The user wants to have several pages at once.
fn asks_several(words: &str) -> bool {
    let low = words.to_lowercase();
    ["also open", "keep it open", "keep them open", "keep that open"].iter().any(|p| low.contains(p))
        || tokens(&low).iter().any(|w| matches!(w.as_str(),
            "compare" | "comparison" | "versus" | "vs" | "both" | "each" | "tabs" | "linganisha"))
}

pub(crate) fn own_tab() -> Option<OwnTab> {
    job(|j| j.own.clone())
}

pub(crate) fn set_own_tab(tab: Option<OwnTab>) {
    job(|j| j.own = tab);
}

/// The app went on in that window with a link or Enter, and `address` is what the page says now.
pub(crate) fn went_on(window: isize, follows: bool, address: Option<String>) {
    job(|j| {
        if let Some(own) = j.own.as_mut().filter(|t| t.window == window) {
            own.followed |= follows;
            if let Some(now) = address.filter(|now| own.followed && site(now) == site(&own.url)) {
                own.seen = Some(now);
            }
        }
    });
}

/// Something was typed or chosen in that window, so its tab is not ours to leave any more.
pub(crate) fn touched(window: isize) {
    job(|j| {
        if j.own.as_ref().is_some_and(|t| t.window == window) {
            j.own = None;
        }
    });
}

pub(crate) fn remember(at: String, window: isize, title: String) {
    let mut state = STATE.lock();
    state.opened.retain(|o| o.at != at);
    state.opened.push(Opened { at, window, title });
    if state.opened.len() > MOST_OPENED {
        state.opened.remove(0);
    }
}

/// A page's title is only final once it has loaded.
pub(crate) fn note_title(address: &str, window: isize, title: &str) {
    let at = normal_url(address);
    if let Some(known) = STATE.lock().opened.iter_mut().find(|o| o.at == at && o.window == window) {
        known.title = title.to_owned();
    }
}

pub(crate) fn remembered(at: &str) -> Option<Opened> {
    STATE.lock().opened.iter().find(|o| o.at == at).cloned()
}

pub(crate) fn placed(window: isize) {
    job(|j| {
        j.placed.insert(window);
    });
}

pub(crate) fn is_placed(window: isize) -> bool {
    job(|j| j.placed.contains(&window))
}

/// True once for each window in a job, and never when windows are being put side by side.
pub(crate) fn first_look(window: isize) -> bool {
    job(|j| j.placed.is_empty() && !asks_side_by_side(&j.words) && j.seen.insert(window))
}

fn tokens(words: &str) -> Vec<String> {
    words.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

const ANOTHER: &[&str] = &["new", "another", "second", "separate", "different", "extra"];
/// "A new Word document" is made inside the app, not with another Word.
const MADE_INSIDE: &[&str] = &["document", "doc", "file", "sheet", "spreadsheet", "workbook", "presentation",
    "slide", "page", "note", "message", "email", "mail", "tab", "project", "folder", "chat"];

/// The word "new", "another" and so on, followed within two words by one of `things`.
fn another_of(words: &[String], things: &[&str]) -> bool {
    words.iter().enumerate().any(|(i, w)| {
        ANOTHER.contains(&w.as_str()) && words[i + 1..].iter().take(2).any(|next| things.contains(&next.as_str()))
    })
}

/// The user's own words ask for a further tab or window.
pub(crate) fn asks_new_tab(words: &str) -> bool {
    let low = words.to_lowercase();
    !asks_same_tab(words) && (another_of(&tokens(words), &["tab", "tabs", "window", "windows"])
        || ["tab baru", "jendela baru", "новой вкладк", "новую вкладк", "новая вкладк", "новом окне", "новое окно",
            "تبويب جديد", "علامة تبويب جديدة", "نافذة جديدة"].iter().any(|p| low.contains(p)))
}

/// The user's own words ask for one more window of an app, not only for the app.
pub(crate) fn asks_new_window(words: &str, names: &[String]) -> bool {
    let low = words.to_lowercase();
    let words = tokens(words);
    let app: Vec<String> = names.iter().flat_map(|n| tokens(n)).filter(|w| !VENDORS.contains(&w.as_str())).collect();
    another_of(&words, &["window", "windows", "instance"])
        || ["jendela baru", "новое окно", "новом окне", "نافذة جديدة"].iter().any(|p| low.contains(p))
        || words.windows(2).enumerate().any(|(i, pair)| {
            ANOTHER.contains(&pair[0].as_str()) && app.contains(&pair[1])
                && !words.get(i + 2).is_some_and(|w| MADE_INSIDE.contains(&w.as_str()))
        })
}

fn asks_side_by_side(words: &str) -> bool {
    ["side by side", "next to each other", "split screen", "split the screen"].iter().any(|p| words.contains(p))
}

const VENDORS: &[&str] = &["microsoft", "windows", "google", "mozilla", "adobe", "apple"];
/// Programs that only start other programs.
const LAUNCHERS: &[&str] = &["update", "chrome_proxy", "msedge_proxy", "cmd", "powershell", "rundll32",
    "explorer", "mmc", "javaw", "pythonw", "wscript"];

fn compact(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn stem_of(path: &str) -> String {
    let file = path.rsplit(['\\', '/']).next().unwrap_or(path).to_lowercase();
    file.strip_suffix(".exe").unwrap_or(&file).to_owned()
}

/// What tells the windows of one app.
#[derive(Debug, Default)]
pub(crate) struct AppKey {
    names: Vec<String>,
    /// Program names without ".exe".
    stems: Vec<String>,
    /// Windows' own settings pages, which no other window may stand for.
    system: bool,
}

/// `target` is what would be started, and `linked` the program a shortcut there points at.
pub(crate) fn app_key(names: &[String], target: &str, linked: Option<(&str, bool)>) -> AppKey {
    let mut key = AppKey { system: target.starts_with("ms-"), ..Default::default() };
    for name in names {
        let plain: String = name.split('(').next().unwrap_or("").to_owned();
        let words: Vec<String> = tokens(&plain);
        let short: Vec<&String> = words.iter().filter(|w| !VENDORS.contains(&w.as_str())).collect();
        let numberless = |w: &&&String| !w.chars().all(|c| c.is_ascii_digit());
        for variant in [words.concat(), short.iter().map(|w| w.as_str()).collect(),
            short.iter().filter(numberless).map(|w| w.as_str()).collect()] {
            if variant.len() >= 2 && !key.names.contains(&variant) {
                key.names.push(variant);
            }
        }
    }
    let low = target.to_lowercase();
    let stem = match linked {
        // With arguments the program is only the host of the app, like a browser for a web app.
        Some((path, has_args)) => Some(stem_of(path)).filter(|s| !has_args && !LAUNCHERS.contains(&s.as_str())),
        None if low.starts_with("ms-settings:") => Some("systemsettings".into()),
        None if low.starts_with("shell:") => low.find(".exe").map(|end| {
            low[..end].rsplit(['\\', '.', '!']).next().unwrap_or("").to_owned()
        }),
        None if low.contains(':') && !low.contains('\\') => None,
        None => Some(stem_of(&low)).filter(|s| !s.ends_with(".lnk")),
    };
    key.stems.extend(stem.filter(|s| !s.is_empty()));
    key
}

pub(crate) fn is_app_window(window: &WindowInfo, key: &AppKey) -> bool {
    let process = stem_of(&window.process_name);
    if process == "explorer" {
        return window.class_name == "CabinetWClass" && key.stems.iter().any(|s| s == "explorer");
    }
    let title = compact(&window.title);
    // Store apps and Settings all run in one host, so only the title tells them apart.
    if process == "applicationframehost" {
        return key.names.contains(&title);
    }
    let program = compact(&process);
    if key.stems.iter().any(|s| compact(s) == program) {
        return true;
    }
    if key.system {
        return false;
    }
    if key.names.iter().any(|n| *n == program || format!("ms{n}") == program || *n == title) {
        return true;
    }
    // "Letter - Word". A page about an app in a browser is not the app.
    !buadive_uia::is_browser_process(&window.process_name)
        && window.title.rsplit_once(" - ").or_else(|| window.title.rsplit_once(" — "))
            .is_some_and(|(_, last)| key.names.iter().any(|n| n.len() >= 3 && *n == compact(last)))
}

/// The same page, however its address is written.
pub(crate) fn normal_url(url: &str) -> String {
    let url = url.trim();
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let (rest, query) = rest.split_once('?').unwrap_or((rest, ""));
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_lowercase();
    let mut out = host.strip_prefix("www.").unwrap_or(&host).to_owned();
    let path = path.trim_end_matches('/');
    if !path.is_empty() {
        out = format!("{out}/{path}");
    }
    let tracking = |name: &str| name.starts_with("utm_")
        || ["fbclid", "gclid", "dclid", "msclkid", "igshid", "mc_cid", "mc_eid", "_ga", "si", "ei", "ved", "sca_esv", "sxsrf"]
            .contains(&name);
    let kept: Vec<&str> = query.split('&')
        .filter(|p| !p.is_empty() && !tracking(p.split('=').next().unwrap_or("")))
        .collect();
    if !kept.is_empty() {
        out = format!("{out}?{}", kept.join("&"));
    }
    // Some apps keep the page after the "#". A mere place on a page is left out.
    if fragment.contains('/') {
        out = format!("{out}#{}", fragment.trim_end_matches('/'));
    }
    out
}

/// Addresses that make something new, or carry text that is not sent yet.
pub(crate) fn always_new(url: &str) -> bool {
    let low = url.to_lowercase();
    let host = normal_url(&low);
    let host = host.split(['/', '?']).next().unwrap_or("");
    host.ends_with(".new") || ["compose", "body=", "/new?", "intent/"].iter().any(|p| low.contains(p))
}

pub(crate) fn site(url: &str) -> String {
    let address = normal_url(url);
    address.split(['/', '?', '#']).next().unwrap_or("").to_owned()
}

/// Whether the next page may replace the one the job opened. A site the user named stays open.
pub(crate) fn may_replace(own: &str, next: &str, words: &str) -> bool {
    let (old, new) = (site(own), site(next));
    let name = match old.as_str() {
        "mail.google.com" => "gmail",
        host => host.rsplit('.').nth(1).unwrap_or(host),
    };
    old == new || name.len() < 3 || !words.to_lowercase().contains(name)
}

fn decoded(s: &str) -> String {
    s.replace('+', " ").replace("%20", " ").to_lowercase()
}

/// A box on the page holds words that the address does not, so somebody typed them.
pub(crate) fn unsent_text(nodes: &[UiNode], url: &str) -> bool {
    let url = decoded(&normal_url(url));
    nodes.iter().filter(|n| n.role == "edit").filter_map(|n| n.value.as_deref()).any(|value| {
        let value = value.trim();
        !value.is_empty() && !url.contains(&decoded(value)) && !url.contains(&decoded(&normal_url(value)))
    })
}

/// The tab that the window was showing when its title was `window_title`.
pub(crate) fn tab_for<'a>(tabs: impl Iterator<Item = &'a str>, window_title: &str) -> Option<&'a str> {
    tabs.filter(|tab| {
        let name = tab.split(" - Memory usage").next().unwrap_or("").trim();
        !name.is_empty() && window_title.strip_prefix(name)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '-']))
    }).max_by_key(|tab| tab.len())
}

/// The title of a document window starts with the file's name.
pub(crate) fn shows_file(title: &str, file: &str) -> bool {
    let title = title.trim_start_matches(['*', '●', ' ']).to_lowercase();
    let file = file.to_lowercase();
    title.strip_prefix(&file).is_some_and(|rest| rest.is_empty() || rest.starts_with(" - ") || rest.starts_with(" — "))
}

/// Whether a window should be made large. Left alone: what cannot be, dialogs, tool windows, full
/// screen, windows snapped to a side and narrow upright ones such as a calculator.
pub(crate) fn should_maximise(w: &WindowShape) -> bool {
    let [left, top, right, bottom] = w.rect;
    let [work_left, work_top, work_right, work_bottom] = w.work;
    let (width, height) = (right - left, bottom - top);
    let (work_width, work_height) = (work_right - work_left, work_bottom - work_top);
    let near = |a: i32, b: i32| (a - b).abs() <= 24;
    let at_side = near(left, work_left) || near(right, work_right);
    let snapped = at_side && (height >= work_height - 24 && width * 5 <= work_width * 3
        || near(width, work_width / 2) && (near(top, work_top) || near(bottom, work_bottom)));
    let full_screen = left <= w.monitor[0] && top <= w.monitor[1] && right >= w.monitor[2] && bottom >= w.monitor[3];
    let narrow = height > width && width * 100 < work_width * 35;
    w.can_maximise && w.can_resize && !w.maximised && !w.minimised && !w.tool && !w.dialog && !w.hidden && !w.ours
        && !snapped && !full_screen && !narrow
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(process: &str, title: &str, class: &str) -> WindowInfo {
        WindowInfo { process_name: process.into(), title: title.into(), class_name: class.into(), ..Default::default() }
    }

    fn key(name: &str, target: &str, linked: Option<(&str, bool)>) -> AppKey {
        app_key(&[name.to_string()], target, linked)
    }

    #[test]
    fn an_app_is_known_by_its_program_and_not_by_a_word_in_a_title() {
        let word = key("Word", r"C:\x\Word.lnk", Some((r"C:\o\WINWORD.EXE", false)));
        assert!(is_app_window(&window("WINWORD.EXE", "Letter - Word", ""), &word));
        assert!(!is_app_window(&window("chrome.exe", "Word tutorial - Google Chrome", ""), &word));
        assert!(!is_app_window(&window("chrome.exe", "Learn - Word", ""), &word));
        assert!(!is_app_window(&window("WordPad.exe", "Document - WordPad", ""), &word));
        let excel = key("excel", r"shell:appsFolder\Microsoft.Office.EXCEL.EXE.15", None);
        assert!(is_app_window(&window("EXCEL.EXE", "Book1 - Excel", ""), &excel));
        assert!(!is_app_window(&window("chrome.exe", "Excel tutorial - YouTube - Google Chrome", ""), &excel));
        let settings = key("Windows Settings", "ms-settings:", None);
        assert!(is_app_window(&window("ApplicationFrameHost.exe", "Settings", ""), &settings));
        assert!(!is_app_window(&window("ApplicationFrameHost.exe", "Calculator", ""), &settings));
        assert!(!is_app_window(&window("game.exe", "Settings", ""), &settings));
        let files = key("File Explorer", "explorer.exe", None);
        assert!(is_app_window(&window("explorer.exe", "Downloads", "CabinetWClass"), &files));
        assert!(!is_app_window(&window("explorer.exe", "Taskbar", "Shell_TrayWnd"), &files));
        assert!(is_app_window(&window("Code.exe", "a.rs - x - Visual Studio Code", ""), &key("vs code", "code", None)));
        assert!(is_app_window(&window("ms-teams.exe", "Chat", ""), &key("Microsoft Teams", r"shell:appsFolder\MSTeams_8w!MSTeams", None)));
        assert!(is_app_window(&window("chrome.exe", "New Tab - Google Chrome", ""), &key("chrome", "chrome.exe", None)));
        let web_app = key("YouTube", r"C:\y.lnk", Some((r"C:\c\chrome.exe", true)));
        assert!(!is_app_window(&window("chrome.exe", "Inbox - Google Chrome", ""), &web_app));
        assert!(is_app_window(&window("gimp-2.10.exe", "Untitled", ""), &key("GIMP 2.10", r"C:\g.lnk", Some((r"C:\g\gimp-2.10.exe", false)))));
    }

    #[test]
    fn only_the_users_words_ask_for_one_more() {
        let notepad = ["notepad".to_string()];
        assert!(asks_new_window("open a new notepad", &notepad));
        assert!(asks_new_window("another window please", &notepad));
        assert!(!asks_new_window("open notepad and write something new", &notepad));
        assert!(!asks_new_window("make a new Word document", &["Word".to_string()]));
        assert!(asks_new_tab("open it in a new tab") && asks_new_tab("buka di tab baru"));
        assert!(!asks_new_tab("open youtube") && !asks_new_tab("what is new on my other tabs"));
    }

    #[test]
    fn one_page_is_known_however_it_is_written() {
        assert_eq!(normal_url("https://www.Example.com/a/?utm_source=x&q=1#top"), "example.com/a?q=1");
        assert_eq!(normal_url("example.com/"), "example.com");
        assert_ne!(normal_url("https://a.com/?q=Cats"), normal_url("https://a.com/?q=cats"));
        assert_ne!(normal_url("https://m.com/#/inbox/1"), normal_url("https://m.com/#/inbox/2"));
        assert!(always_new("https://docs.new") && always_new("https://mail.google.com/mail/?view=cm&body=hi"));
        assert!(!always_new("https://news.com/a"));
    }

    #[test]
    fn its_own_tab_is_known_by_the_address() {
        let own = |url: &str| OwnTab { theirs: false, ..OwnTab::found(1, url.into()) };
        let results = own("https://www.youtube.com/results?search_query=Diamond+Platnumz");
        assert!(results.shows("https://www.youtube.com/results?search_query=diamond%20platnumz&themeRefresh=1"));
        assert!(results.may_go_to("https://www.youtube.com/results?search_query=Zuchu", "open youtube and search for zuchu"));
        assert!(own("https://www.youtube.com/").shows("youtube.com"));
        // A video the user went to in another tab.
        assert!(!results.shows("https://www.youtube.com/watch?v=abc"));
        assert!(OwnTab { followed: true, ..results.clone() }.shows("https://www.youtube.com/watch?v=abc"));
        // In a later request only the same site, or a list of web results, gives way.
        let later = OwnTab { earlier: true, ..results };
        assert!(later.may_go_to("https://www.youtube.com/", "youtube") && !later.may_go_to("https://bbc.com", "the news"));
        assert!(OwnTab { earlier: true, ..own("https://www.google.com/search?q=a") }.may_go_to("https://bbc.com", ""));
        assert!(is_search_page("https://duckduckgo.com/?q=a") && !is_search_page("https://github.com/search?q=a"));
    }

    #[test]
    fn a_tab_that_was_there_is_used_again_only_if_nothing_is_lost() {
        let zuchu = "https://www.youtube.com/results?search_query=Zuchu";
        for (now, next, may) in [("youtube.com/results?search_query=Diamond+Platnumz", zuchu, true), ("https://www.youtube.com/", zuchu, true),
            ("https://www.youtube.com/watch?v=Y3aZ", zuchu, false), ("https://www.amazon.com/s?k=lamp", "https://www.amazon.com/s?k=desk", true),
            ("https://www.google.com/search?q=a", zuchu, false), ("https://docs.google.com/document/d/1/edit", "https://docs.google.com/document/u/0/", false)] {
            assert_eq!(OwnTab::found(1, now.into()).may_go_to(next, ""), may, "{now} -> {next}");
        }
        assert!(asks_same_tab("Search for Zuchu, use the same tab.") && !asks_same_tab("search for zuchu in a new tab"));
        assert!(!asks_new_tab("don't open a new tab") && !asks_new_tab("no new tab please") && asks_new_tab("open it in a new tab"));
    }

    #[test]
    fn several_pages_only_when_they_are_wanted() {
        for (words, several) in [("compare the iphone and the pixel", true), ("open both reviews", true),
            ("also open the other one", true), ("search youtube for diamond then for zuchu", false)] {
            assert_eq!(asks_several(words), several, "{words}");
        }
    }

    #[test]
    fn which_tab_may_be_used_again() {
        assert!(may_replace("https://google.com/search?q=a", "https://b.org/x", "what is a"));
        assert!(!may_replace("https://youtube.com", "https://mail.google.com", "open youtube and gmail"));
        assert!(may_replace("https://youtube.com", "https://youtube.com/results?q=a", "open youtube and search a"));
        let edit = |value: &str| UiNode { role: "edit".into(), value: Some(value.into()), ..Default::default() };
        let url = "https://www.google.com/search?q=blue+whale";
        assert!(!unsent_text(&[edit("google.com/search?q=blue+whale"), edit("blue whale")], url));
        assert!(unsent_text(&[edit("dear sam")], url));
        let tabs = ["Inbox - Memory usage - 90 MB", "In", "News"];
        assert_eq!(tab_for(tabs.into_iter(), "Inbox - Google Chrome"), Some(tabs[0]));
        assert_eq!(tab_for(tabs.into_iter(), "Other - Google Chrome"), None);
        assert!(shows_file("*notes.txt - Notepad", "notes.txt"));
        assert!(!shows_file("old notes.txt - Notepad", "notes.txt") && !shows_file("notes - Word", "notes.docx"));
    }

    #[test]
    fn only_ordinary_small_windows_are_made_large() {
        let small = WindowShape {
            can_maximise: true, can_resize: true, rect: [200, 100, 1100, 700],
            work: [0, 0, 1920, 1040], monitor: [0, 0, 1920, 1080], ..Default::default()
        };
        assert!(should_maximise(&small));
        for not in [
            WindowShape { maximised: true, ..small },
            WindowShape { dialog: true, ..small },
            WindowShape { tool: true, ..small },
            WindowShape { can_maximise: false, ..small },
            WindowShape { ours: true, ..small },
            WindowShape { rect: [0, 0, 1920, 1080], ..small },
            WindowShape { rect: [960, 0, 1920, 1040], ..small },
            WindowShape { rect: [-7, 0, 967, 1047], ..small },
            WindowShape { rect: [500, 100, 830, 620], ..small },
        ] {
            assert!(!should_maximise(&not), "{not:?}");
        }
    }
}
