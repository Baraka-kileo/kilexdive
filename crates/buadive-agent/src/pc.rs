//! What the AI should know about this PC and cannot see: read by the app without AI, sent once for each job.
//! Each setting is read by itself, since a PC in one country often has the number style of another.
use std::collections::HashMap;

/// Settings of Windows. Empty where nothing was found.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Pc {
    pub country: String,
    pub decimal: String,
    pub list: String,
    pub dates: String,
    pub browser: String,
}

#[cfg(windows)]
fn setting(key: &str, name: &str) -> String {
    use windows::core::HSTRING;
    use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let mut buf = [0u16; 260];
    let mut size = std::mem::size_of_val(&buf) as u32;
    // SAFETY: the buffer and its size in bytes belong together, and Windows ends the text with a zero.
    let read = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(key), &HSTRING::from(name), RRF_RT_REG_SZ, None,
            Some(buf.as_mut_ptr().cast()), Some(&mut size))
    };
    if read.is_err() {
        return String::new();
    }
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

#[cfg(windows)]
pub(crate) fn read() -> Pc {
    const NUMBERS: &str = r"Control Panel\International";
    let browser = setting(r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\https\UserChoice", "ProgId");
    let known = [("chrome", "Chrome"), ("edge", "Edge"), ("firefox", "Firefox"), ("brave", "Brave"), ("opera", "Opera")];
    let low = browser.to_lowercase();
    Pc {
        country: setting(r"Control Panel\International\Geo", "Name"),
        decimal: setting(NUMBERS, "sDecimal"),
        list: setting(NUMBERS, "sList"),
        dates: setting(NUMBERS, "sShortDate"),
        browser: known.iter().find(|(id, _)| low.contains(id)).map(|(_, name)| name.to_string()).unwrap_or_default(),
    }
}

#[cfg(not(windows))]
pub(crate) fn read() -> Pc {
    Pc::default()
}

impl Pc {
    /// The line for the start of a job.
    pub fn card(&self, now: &str) -> String {
        let mut line = format!("[PC] Now {now}.");
        for (what, value) in [("Country", &self.country), ("Dates", &self.dates), ("Main browser", &self.browser)] {
            if !value.is_empty() {
                line += &format!(" {what} {value}.");
            }
        }
        if !self.decimal.is_empty() {
            line += &format!(" Numbers like 1{}5.", self.decimal);
        }
        line + "\n"
    }

    /// What matters only in the app in front. Sent when the job first gets there.
    pub fn about_app(&self, process: &str) -> Option<String> {
        if !process.to_lowercase().starts_with("excel") || self.decimal.is_empty() {
            return None;
        }
        // Excel cannot take the same sign for both, so it falls back to a semicolon.
        let between = if self.list.is_empty() || self.list == self.decimal { ";" } else { &self.list };
        Some(format!(
            "[EXCEL] Formulas here most likely need {between} between their parts. Enter one formula and see its result before the others.\n"
        ))
    }
}

pub(crate) fn now() -> String {
    chrono::Local::now().format("%A %Y-%m-%d %H:%M (UTC%:z)").to_string()
}

/// Notices when the same text is entered again and again. Each time looks like a success, so no error tells.
#[derive(Debug, Default)]
pub(crate) struct Entered(HashMap<String, usize>);

impl Entered {
    /// Returns what to tell the AI at the third time.
    pub fn again(&mut self, tool: &str, args: &serde_json::Value) -> Option<String> {
        if !matches!(tool, "type_text" | "clipboard_write") {
            return None;
        }
        let text = args.get("text").and_then(|v| v.as_str())?;
        // The table around a formula changes from try to try, the formula does not.
        let from = text.find('=').unwrap_or(0);
        let key: String = text[from..].chars().filter(|c| !c.is_whitespace()).take(40).collect();
        if key.chars().count() < 12 {
            return None;
        }
        let times = self.0.entry(key).or_default();
        *times += 1;
        (*times >= 3).then(|| format!(
            "You entered nearly the same text {times} times, so it does not work this way. Do not enter it again. Find the reason with one small test, then do it another way."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn pc(decimal: &str, list: &str) -> Pc {
        Pc { country: "TZ".into(), decimal: decimal.into(), list: list.into(), dates: "yyyy/MM/dd".into(), browser: "Chrome".into() }
    }

    #[test]
    fn the_card_is_short_and_leaves_out_what_is_unknown() {
        let card = pc(",", ",").card("Wednesday 2026-12-30 02:00 (UTC+02:00)");
        assert!(card.contains("Country TZ.") && card.contains("1,5") && card.chars().count() < 170, "{card}");
        assert_eq!(Pc::default().card("Monday"), "[PC] Now Monday.\n");
        assert!(now().contains("UTC"));
    }

    #[test]
    fn excel_gets_the_sign_that_its_formulas_need() {
        assert!(pc(",", ",").about_app("EXCEL.EXE").unwrap().contains("need ; between"));
        assert!(pc(",", ";").about_app("EXCEL.EXE").unwrap().contains("need ; between"));
        assert!(pc(".", ",").about_app("excel.exe").unwrap().contains("need , between"));
        assert_eq!(pc(",", ";").about_app("winword.exe"), None);
        assert_eq!(Pc::default().about_app("excel.exe"), None);
    }

    #[test]
    fn the_same_formula_in_another_table_counts_as_the_same() {
        let mut entered = Entered::default();
        let formula = "=SUMIF(Sales!$C$2:$C$61,A2,Sales!$E$2:$E$61)";
        assert_eq!(entered.again("type_text", &json!({"text": formula})), None);
        assert_eq!(entered.again("clipboard_write", &json!({"text": format!("Town\tTotal\nArusha\t{formula}")})), None);
        assert!(entered.again("clipboard_write", &json!({"text": format!("Town\tTotal sales\nArusha\t{formula}")})).is_some());
        for _ in 0..5 {
            assert_eq!(entered.again("type_text", &json!({"text": "Paid"})), None, "short words are often repeated");
            assert_eq!(entered.again("click", &json!({"name": "The next page of results"})), None);
        }
    }
}
