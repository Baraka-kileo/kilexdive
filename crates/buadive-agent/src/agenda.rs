//! Only user events can change the stack. Each paused goal owns its progress and verification state.
use crate::task_record::{CommittedEffect, TodoItem, UtteranceRecord};
use buadive_core::{SteerEvent, SteerSource};
use buadive_uia::WindowInfo;

#[derive(Clone, Debug)]
pub(crate) struct Paused {
    pub input: SteerEvent,
    pub prefix: String,
    pub actions: Vec<String>,
    pub last_result: String,
    pub window: Option<WindowInfo>,
    pub verify: bool,
    pub passes: usize,
    pub round: usize,
    /// The user's own sentences, the finished steps and the remaining steps of this goal.
    pub said: Vec<UtteranceRecord>,
    pub done: Vec<CommittedEffect>,
    pub left: Vec<String>,
    pub todo: Vec<TodoItem>,
}

#[derive(Debug)]
pub(crate) enum Change {
    Interrupt(SteerEvent),
    Replace(SteerEvent),
    Discard,
    DropPrevious,
    DropOriginal,
    Stop,
    Finished,
}

/// Extracts the post-reversal tail from a mid-sentence self-reversal like
/// `"Then on scratch that, open docs and write a story"`.
pub(crate) fn strip_mid_sentence_reversal(raw_text: &str) -> Option<String> {
    let raw = clean(raw_text);
    let english = buadive_core::russian::interpret(&raw)
        .or_else(|| buadive_core::arabic::interpret(&raw));
    let text = english.as_deref().unwrap_or(&raw);
    for marker in [
        " scratch that",
        " never mind",
        " nevermind",
        " forget that",
        " cancel that",
    ] {
        if let Some(pos) = text.rfind(marker) {
            let tail = text[pos + marker.len()..].trim_start_matches([' ', ',', '.', '?', '!']);
            let tail = tail.strip_prefix("and ").unwrap_or(tail).trim();
            if tail.is_empty() {
                return Some(String::new());
            }
            if let Some(index) = raw_text.to_ascii_lowercase().rfind(tail) {
                return Some(raw_text[index..].trim().to_owned());
            }
            return Some(tail.to_owned());
        }
    }
    None
}

fn clean(s: &str) -> String {
    s.trim()
        .trim_end_matches(['.', '!', '?', ','])
        .to_lowercase()
        .replace('’', "'")
}

/// Words that carry no request of their own at the start of a sentence.
const FILLER_LEADS: &[&str] = &["okay", "ok", "alright", "please", "uh", "um", "hmm", "so", "well", "bro", "yeah", "hey"];

/// Openings that clearly start a separate job.
const NEW_JOB_OPENERS: &[&str] = &[
    "new task", "next task", "another thing", "another task", "something else", "separately", "in the meantime",
    "meanwhile", "while that", "while that's", "while you do", "while you're doing", "while you are doing",
];

/// Polite words in front of a command.
const COMMAND_LEADS: &[&str] = &[
    "okay", "ok", "please", "so", "well", "hey", "can you", "could you", "will you", "would you", "just",
];

/// Verbs that start a job of their own. Verbs such as "click", "play", "search" and "scroll" are
/// left out: spoken after another request they are nearly always its next step.
const JOB_VERBS: &[&str] = &["open", "launch", "book", "remind", "schedule", "check"];

/// Typed text is sent on purpose and complete, so more verbs count.
const TYPED_JOB_VERBS: &[&str] = &[
    "draw", "write", "find", "search", "create", "calculate", "send", "play", "look", "show", "tell", "go", "download",
    "translate", "summarize", "summarise",
];

/// Words that point at something the running job already has on screen.
const POINTS_BACK: &[&str] = &[
    "it", "that", "this", "these", "those", "them", "there", "one", "ones", "same", "result", "results", "link", "video",
    "menu", "tab", "button", "if", "whether",
];

/// `rest` of `text` after the whole word or phrase `lead`.
fn after_word<'a>(text: &'a str, lead: &str) -> Option<&'a str> {
    text.strip_prefix(lead)
        .filter(|rest| !rest.starts_with(|c: char| c.is_alphanumeric() || c == '\''))
}

/// Removes any of `leads` from the start, but never the whole text.
fn without_leads<'a>(text: &'a str, leads: &[&str]) -> &'a str {
    let mut text = text;
    while let Some(rest) = leads.iter().find_map(|lead| after_word(text, lead)) {
        let rest = rest.trim_start_matches([' ', ',', '.']);
        if rest.is_empty() {
            break;
        }
        text = rest;
    }
    text
}

/// Lower case, with a known Russian, Arabic or Indonesian opening in English.
fn to_matchable(s: &str) -> String {
    let raw = clean(s);
    buadive_core::to_english(&raw).unwrap_or(raw)
}

pub(crate) fn spoken_words(s: &str) -> Vec<String> {
    clean(s)
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|w| !w.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The user takes the request back. Only this may clear what was said before.
pub(crate) fn is_discard(s: &str) -> bool {
    let text = to_matchable(s);
    let text = without_leads(without_leads(&text, FILLER_LEADS), &["no", "actually", "wait", "okay", "um", "uh"]);
    [
        "never mind", "nevermind", "scratch that", "scratch this", "forget that", "forget this", "cancel that",
        "cancel this",
    ]
    .iter()
    .any(|phrase| after_word(text, phrase).is_some())
}

/// "actually make it Saturday", "no, the left one", "blue instead": the newer words win, and the
/// rest of the request still holds.
pub(crate) fn is_correction(s: &str) -> bool {
    let text = to_matchable(s);
    let text = without_leads(&text, FILLER_LEADS);
    text.ends_with(" instead")
        || [
            "no", "wait", "actually", "instead", "i mean", "i meant", "not", "sorry", "don't", "do not",
            "i didn't say", "i didnt say", "why did you",
        ]
        .iter()
        .any(|lead| after_word(text, lead).is_some())
}

/// Only "wait" or "hold on", with nothing to change yet.
pub(crate) fn is_bare_hold(s: &str) -> bool {
    let text = to_matchable(s);
    let joined = spoken_words(without_leads(&text, FILLER_LEADS)).join(" ");
    matches!(
        joined.as_str(),
        "wait" | "wait wait" | "no wait" | "wait no" | "hold on" | "hold up" | "wait a second" | "wait a minute"
            | "wait a moment" | "hold on a second" | "wait pause" | "wait pause it"
    )
}

/// "continue", "go on", "keep going": carry on with the job there is, never another one.
pub(crate) fn is_continue(s: &str) -> bool {
    let text = to_matchable(s);
    let text = without_leads(&text, FILLER_LEADS);
    let text = without_leads(text, &["yes", "and", "now", "just", "can you", "could you", "please"]);
    let joined = spoken_words(text).join(" ");
    matches!(
        joined.as_str(),
        "go on" | "go ahead" | "go on please" | "go ahead please" | "proceed" | "next" | "next step"
            | "do the next step" | "do the rest" | "finish it"
    ) || ["continue", "keep going", "carry on"]
        .iter()
        .any(|lead| after_word(text, lead).is_some())
}

/// Only sounds and fillers: "mm-hmm", "uh, so". "Okay" or "yeah" alone may be an answer, so it is not.
fn only_sounds(s: &str) -> bool {
    let is_sound = |w: &str| {
        matches!(
            w,
            "uh" | "um" | "umm" | "hm" | "hmm" | "hmmm" | "mm" | "mmm" | "mhm" | "huh" | "er" | "erm" | "ah" | "so"
                | "well" | "うん" | "んー" | "えっと" | "あの" | "嗯" | "啊" | "음" | "어"
        )
    };
    let words = spoken_words(s);
    words.iter().all(|w| is_sound(w) || FILLER_LEADS.contains(&w.as_str()))
        && (words.is_empty() || words.iter().any(|w| is_sound(w)))
}

/// While nothing runs, this speech asks for nothing and must not start a job: "mm-hmm", "hold on".
pub fn is_only_noise(ev: &SteerEvent) -> bool {
    matches!(ev.source, SteerSource::VoicePartial | SteerSource::VoiceFinal)
        && (only_sounds(&ev.text) || is_bare_hold(&ev.text) || is_lone_letter(&ev.text) || is_thanks(&ev.text))
}

/// Nice to hear, and nothing to do.
fn is_thanks(text: &str) -> bool {
    matches!(spoken_words(text).join(" ").as_str(), "thank you" | "thanks" | "thank you so much" | "thank you very much" | "bye" | "bye bye" | "asante" | "asante sana")
}

/// One letter is a cut off word or a sound of the room. In scripts without capitals it can be a word.
fn is_lone_letter(text: &str) -> bool {
    let mut letters = text.chars().filter(|c| c.is_alphanumeric());
    letters.next().is_some_and(|c| c.is_lowercase() || c.is_uppercase()) && letters.next().is_none()
}

/// Speech that must not become part of the request: "um", "thank you", or a cough heard as "うん。".
/// Text the user is dictating ("reply" ... "thank you") is kept, and so is everything typed.
pub(crate) fn is_noise(active_text: &str, ev: &SteerEvent) -> bool {
    if !matches!(ev.source, SteerSource::VoicePartial | SteerSource::VoiceFinal) {
        return false;
    }
    // "wait" may be the start of "wait, make it blue". The finished sentence decides.
    if !ev.is_final && is_bare_hold(&ev.text) {
        return true;
    }
    if only_sounds(&ev.text) {
        return true;
    }
    let words = spoken_words(&ev.text);
    let pleasantry = matches!(
        words.join(" ").as_str(),
        "thank you" | "thanks" | "thank you so much" | "thank you very much" | "bye" | "bye bye" | "hello" | "hi"
            | "cool" | "nice" | "awesome" | "perfect" | "great" | "can you hear me"
    );
    let dictating = unfinished_request(active_text)
        || spoken_words(active_text).last().is_some_and(|w| {
            matches!(
                w.as_str(),
                "comment" | "say" | "saying" | "type" | "write" | "reply" | "message" | "post" | "answer"
            )
        });
    pleasantry && !dictating
}

/// The object is still missing: "draw a", "search for". Worth waiting for even mid-sentence.
const ACTION_VERBS: &[&str] = &[
    "click", "press", "tap", "type", "enter", "close", "quit", "exit", "scroll", "minimize", "minimise", "maximize",
    "maximise", "move", "put", "snap", "switch", "select", "choose", "pick", "copy", "paste", "cut", "delete", "remove",
    "clear", "undo", "redo", "save", "stop", "pause", "resume", "skip", "mute", "turn", "set", "change", "start", "run",
    "install", "uninstall", "update", "restart", "read", "explain", "describe", "teach", "help", "compare", "circle",
    "highlight", "mark", "point", "label", "count", "add", "make", "build", "edit", "rename", "drag", "drop", "zoom",
    "resize", "reply", "message", "text", "email", "call", "post", "share", "watch", "listen", "record", "log", "sign",
    "fill", "get", "give", "take", "bring", "hide", "list", "sort", "filter", "google", "convert", "fix", "finish",
    "what", "what's", "who", "when", "where", "which", "why", "how", "does", "did", "refresh", "reload",
    "back", "print", "draft", "organize", "organise", "clean", "transcribe", "keep", "continue", "use", "try", "do",
    "fungua", "funga", "andika", "tafuta", "tuma", "cheza", "soma", "onyesha", "nionyeshe", "bonyeza", "tafsiri",
    "eleza", "nieleze", "weka", "futa", "badilisha", "chora", "simamisha", "anza", "ongeza", "punguza", "nipe", "niambie",
];

fn is_action(word: &str) -> bool {
    JOB_VERBS.contains(&word) || TYPED_JOB_VERBS.contains(&word) || ACTION_VERBS.contains(&word)
}

/// How many words so far ask for something. None for a language this list does not know.
pub(crate) fn actions_named(s: &str) -> Option<usize> {
    let text = to_matchable(s);
    text.is_ascii().then(|| spoken_words(&text).iter().filter(|w| is_action(w)).count())
}

/// Words in front of an instruction that ask for nothing themselves.
const REQUEST_LEADS: &[&str] = &[
    "okay", "ok", "alright", "please", "uh", "um", "umm", "hmm", "so", "well", "bro", "yeah", "yes", "hey", "no",
    "actually", "now", "first", "then", "and", "also", "just", "can you", "could you", "will you", "would you",
    "i want you to", "i need you to", "i want to", "help me", "let's", "go ahead",
];

/// What follows these is the user's own text, so only another instruction shows that it has ended.
const TAKES_TEXT: &[&str] = &[
    "tell", "say", "type", "write", "send", "reply", "message", "text", "email", "post", "remind", "translate", "tuma",
    "andika", "tafsiri",
];

/// One part of a sentence, from its verb on: "so can you open Spotify" gives "open spotify".
fn from_its_verb(clause: &str) -> &str {
    let acts = |text: &str| spoken_words(text).first().is_some_and(|w| is_action(w));
    // After a colon comes what is really asked, as in the mark before a correction.
    let clause = without_leads(clause.rsplit(": ").next().unwrap_or(clause), REQUEST_LEADS);
    if acts(clause) {
        return clause;
    }
    ["can you ", "could you ", "please ", "want you to ", "need you to "]
        .iter()
        .filter_map(|lead| clause.rfind(lead).map(|at| without_leads(&clause[at + lead.len()..], REQUEST_LEADS)))
        .find(|rest| acts(rest))
        .unwrap_or(clause)
}

/// "What does this mean", "explain to me", "show me how": only the whole sentence can be answered.
fn wants_an_answer(clause: &str) -> bool {
    let words = spoken_words(clause);
    let first = words.first().map_or("", String::as_str);
    matches!(first, "is" | "are" | "am" | "was" | "were" | "do" | "does" | "did" | "should")
        || after_word(clause, "tell me").is_some()
        || words.iter().any(|w| {
            matches!(
                w.as_str(),
                "what" | "what's" | "whats" | "who" | "who's" | "whose" | "when" | "where" | "where's" | "which" | "why"
                    | "how" | "how's" | "explain" | "describe" | "teach" | "compare" | "summarize" | "summarise" | "nini"
                    | "nani" | "gani" | "wapi" | "vipi" | "kwanini" | "eleza" | "nieleze" | "niambie"
            )
        })
}

/// Small words that are not yet the thing an instruction is about.
fn is_small(word: &str) -> bool {
    matches!(
        word,
        "me" | "us" | "a" | "an" | "the" | "my" | "your" | "to" | "for" | "with" | "at" | "on" | "in" | "off" | "out"
            | "please" | "just"
    )
}

/// Whether nothing the user says next is needed to do this part. `goes_on`: they already began the next one.
/// `then_acts`: that next one is an instruction too.
fn is_finished_part(clause: &str, goes_on: bool, then_acts: bool) -> bool {
    let words = spoken_words(clause);
    let Some(verb) = words.first().map(String::as_str).filter(|w| is_action(w)) else { return false };
    if unfinished_request(clause) || (TAKES_TEXT.contains(&verb) && !then_acts) {
        return false;
    }
    let last = words[words.len() - 1].as_str();
    if words.len() == 1 {
        return goes_on
            && matches!(verb, "stop" | "pause" | "resume" | "mute" | "refresh" | "reload" | "undo" | "redo" | "save" | "skip");
    }
    let cut_off = match last {
        "this" | "that" | "these" | "those" => !goes_on,
        "up" => verb != "scroll",
        "is" | "am" | "are" | "was" | "were" | "will" | "i" | "i'm" | "he" | "she" | "we" | "they" | "you" | "but" | "so"
        | "umm" | "hmm" | "er" | "erm" | "from" | "about" | "into" | "than" | "very" | "some" | "any" | "first"
        | "second" | "third" | "next" | "new" | "other" | "na" | "kwa" | "ya" | "wa" | "la" | "za" | "cha" | "katika" => true,
        _ => false,
    };
    !cut_off && words[1..].iter().any(|w| !is_small(w))
}

/// The instructions in half a sentence that can be done before the user has finished it. In doubt a
/// part is left out, and then the end of the sentence decides. So is a language the verbs here do not cover.
pub(crate) fn finished_requests(s: &str) -> Vec<String> {
    let text = to_matchable(s).replace(['?', '!'], ".").replace(" halafu", " then").replace(" kisha", " then");
    let goes_on = matches!(text.split_whitespace().next_back(), Some("and" | "then"));
    let text = format!("{text} ");
    let parts: Vec<&str> = crate::commands::clauses(&text).into_iter().map(from_its_verb).collect();
    let acts = |part: &&str| spoken_words(part).first().is_some_and(|w| is_action(w));
    let mut found = Vec::new();
    for (at, part) in parts.iter().enumerate() {
        // "How do I open the settings and click it": what follows belongs to the question.
        if wants_an_answer(part) {
            break;
        }
        let next = parts.get(at + 1);
        if is_finished_part(part, goes_on || next.is_some(), next.is_some_and(acts)) {
            found.push((*part).to_owned());
        }
    }
    found
}

/// Whether these instructions are done once something was opened: "open youtube", not "open the mail from Ana".
pub(crate) fn only_opens(requests: &[String]) -> bool {
    !requests.is_empty()
        && requests.iter().all(|r| {
            r.split_whitespace().count() <= 3 && ["open", "launch", "fungua"].iter().any(|verb| after_word(r, verb).is_some())
        })
}

/// After a pause the user goes on with the question they asked. The answer to its first half is then
/// out of date. An instruction is no part of a question, and "okay" or "thank you" adds nothing.
pub(crate) fn goes_on_asking(active: &SteerEvent, ev: &SteerEvent) -> bool {
    let asked = to_matchable(&active.text).replace(['?', '!'], ".");
    ev.is_user_intent()
        && !same_sentence(active, ev)
        && crate::commands::clauses(&asked).into_iter().any(|part| wants_an_answer(from_its_verb(part)))
        && !is_noise(&active.text, ev)
        && !is_continue(&ev.text)
        && !matches!(clean(&ev.text).as_str(), "yes" | "yeah" | "no" | "okay" | "ok")
        && finished_requests(&ev.text).is_empty()
}

/// The request was cut off right where its object comes: "can you open".
pub(crate) fn ends_in_action(s: &str) -> bool {
    unfinished_request(s) || spoken_words(&to_matchable(s)).iter().rev().take(2).any(|w| is_action(w))
}

#[test]
fn talk_with_others_is_checked_and_what_steers_the_job_is_not() {
    let job = SteerEvent::voice_final("Find a cheap hotel in Mwanza", 6).in_session(1).in_utterance(1);
    let later = |text: &str, seconds: i64| {
        let mut ev = SteerEvent::voice_final(text, 3).in_session(1).in_utterance(2);
        ev.timestamp = job.timestamp + chrono::Duration::seconds(seconds);
        ev
    };
    for talk in ["My brother came back yesterday", "Ooh, movies", "for two people", "nitakupigia baadaye", "give me my charger"] {
        assert!(may_be_overheard(&job, &later(talk, 20), false), "{talk}");
    }
    for ours in ["stop", "no, in Arusha", "continue", "wait", "yes", "never mind", "mm-hmm"] {
        assert!(!may_be_overheard(&job, &later(ours, 20), false), "{ours}");
    }
    for same_breath in ["and send it to Asha", "compare three of them"] {
        assert!(!may_be_overheard(&job, &later(same_breath, 2), false), "{same_breath}");
        assert!(may_be_overheard(&job, &later(same_breath, 2), true), "in a lesson: {same_breath}");
    }
    assert!(!may_be_overheard(&job, &later("stop", 2), true));
    let typed = SteerEvent::text_final("My brother came back", 4);
    assert!(!may_be_overheard(&job, &typed, true), "typed words are always meant");
    let mut goes_on = later("in Mwanza near the lake", 1);
    goes_on.utterance = Some(1);
    assert!(!may_be_overheard(&job, &goes_on, false), "still the same sentence");
}

#[test]
fn a_sentence_without_a_request_is_known() {
    for talk in ["There is a man outside", "One day I will go to Zanzibar", "Someone told me", "Ooh, movies"] {
        assert!(asks_nothing(talk), "{talk}");
    }
    for ours in ["open YouTube", "what is this", "can you help", "so I want a graph", "click it for me", "nionyeshe bei", "no, the other one", "continue"] {
        assert!(!asks_nothing(ours), "{ours}");
    }
}

#[test]
fn talk_that_asks_for_nothing_yet_is_heard() {
    assert_eq!(actions_named("You see, I have this bottle"), Some(0));
    assert_eq!(actions_named("Okay, my name is"), Some(0));
    assert_eq!(actions_named("this bottle, can you open Spotify"), Some(1));
    assert!(ends_in_action("Can you open"));
    assert!(ends_in_action("Can you click the"));
    assert!(!ends_in_action("Can you open my photos from yesterday"));
}

pub(crate) fn missing_object(s: &str) -> bool {
    if buadive_core::russian::is_unfinished(s) || buadive_core::arabic::is_unfinished(s) {
        return true;
    }
    let text = clean(s);
    ["draw a", "draw an", "draw the", "paint a", "sketch a", "open the",
     "find the", "search for", "show me where", "make a", "create a", "like a"]
        .iter().any(|tail| text == *tail || text.ends_with(&format!(" {tail}")))
}

/// A VAD boundary after a determiner isn't a new task, even if the
/// recognizer emitted a final transcript for the first half.
pub(crate) fn unfinished_request(s: &str) -> bool {
    missing_object(s) || dangling_end(s)
}

/// The last words need something after them: "go to", "a file called", "can you".
fn dangling_end(s: &str) -> bool {
    let raw = s.trim();
    if raw.ends_with("...") || raw.ends_with('…') || raw.ends_with(',') {
        return true;
    }
    let text = clean(s);
    if NEW_JOB_OPENERS.contains(&text.as_str())
        || ["can you", "could you", "i want", "i need", "let me say"]
            .iter()
            .any(|tail| text == *tail || text.ends_with(&format!(" {tail}")))
    {
        return true;
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    let Some(last) = words.last().copied() else {
        return false;
    };
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    match last {
        "a" | "an" | "the" | "my" | "your" | "its" | "it's" | "of" | "and" | "or" | "then" | "called" | "because"
        | "if" | "uh" | "um" => true,
        // "what is this for" is a complete question.
        "to" | "for" | "with" | "at" | "by" | "like" => {
            !matches!(words[0], "what" | "what's" | "who" | "where" | "which" | "whose")
        }
        // "turn it on" and "log in" are complete.
        "in" | "on" => !has(&[
            "turn", "switch", "zoom", "log", "sign", "go", "keep", "leave", "put", "carry", "hold", "come", "move",
            "plug", "fill", "hang", "what", "what's", "which",
        ]),
        // "press enter three times" and "open Disney Plus" are complete.
        "times" | "plus" | "minus" => has(&["calculate", "compute", "multiply", "what", "what's"]),
        _ => false,
    }
}

/// A clear opener ("new task, ...", "in the meantime ...").
fn opens_new_job(text: &str) -> bool {
    let text = without_leads(text, FILLER_LEADS);
    let text = without_leads(text, &["and", "also"]);
    NEW_JOB_OPENERS.iter().any(|lead| after_word(text, lead).is_some())
}

/// A whole command that does not lean on the running job. Anything doubtful is not one.
fn complete_new_command(text: &str, typed: bool) -> bool {
    let text = without_leads(text, COMMAND_LEADS);
    if unfinished_request(text) {
        return false;
    }
    let words: Vec<&str> = text
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() < 2 {
        return false;
    }
    let verb = words[0];
    if !JOB_VERBS.contains(&verb) && !(typed && TYPED_JOB_VERBS.contains(&verb)) {
        return false;
    }
    if verb == "remind" {
        return true;
    }
    // "open the second ..." is about what is already on screen.
    if verb == "open" && words[1] == "the" {
        return false;
    }
    let last = words[words.len() - 1];
    !matches!(last, "first" | "second" | "third" | "next" | "last" | "new" | "other")
        && !words[1..].iter().any(|w| POINTS_BACK.contains(w))
}

/// Whether these words alone, without looking at the running job, ask for a separate one.
pub(crate) fn starts_new_job(ev: &SteerEvent) -> bool {
    if is_correction(&ev.text) || is_continue(&ev.text) {
        return false;
    }
    let text = to_matchable(&ev.text);
    let typed = matches!(ev.source, SteerSource::TextPartial | SteerSource::TextFinal);
    opens_new_job(&text) || complete_new_command(&text, typed)
}

/// Both events belong to one spoken sentence.
fn same_sentence(a: &SteerEvent, b: &SteerEvent) -> bool {
    a.session.is_some() && a.session == b.session && a.utterance.is_some() && a.utterance == b.utterance
}

/// By now it is clear what the sentence is about, so the work on it starts while the user speaks on.
fn is_long_enough(ev: &SteerEvent) -> bool {
    ev.text.split_whitespace().count() >= 8
}

/// Pauses inside one request are shorter than this.
const ONE_BREATH_MS: i64 = 6000;

/// Speech during a job that may be talk with someone else. It is checked while the work goes on. What stops,
/// corrects or answers is never held up, and neither is the next instruction in one breath. In a lesson the
/// user does the clicking and nothing is lost by a second of care, so there everything else is checked.
pub(crate) fn may_be_overheard(active: &SteerEvent, ev: &SteerEvent, lesson: bool) -> bool {
    if !matches!(ev.source, SteerSource::VoicePartial | SteerSource::VoiceFinal)
        || !ev.is_user_intent() || same_sentence(active, ev) || is_noise(&active.text, ev)
        || is_bare_hold(&ev.text) || is_continue(&ev.text) || is_discard(&ev.text)
        || matches!(clean(&ev.text).as_str(), "yes" | "yeah" | "yep" | "no" | "okay" | "ok" | "ndiyo" | "hapana" | "sawa")
    {
        return false;
    }
    let mut whole = ev.clone();
    whole.is_final = true;
    match route(active, &whole) {
        Some(Change::Interrupt(_)) => return lesson,
        Some(_) => return false,
        None => {}
    }
    if lesson {
        return true;
    }
    if is_correction(&ev.text) || unfinished_request(&active.text) {
        return false;
    }
    let text = to_matchable(&ev.text);
    let first = spoken_words(&text).into_iter().next().unwrap_or_default();
    let goes_on = matches!(first.as_str(), "and" | "also" | "then" | "na" | "halafu" | "kisha" | "pia" | "dan" | "lalu");
    let one_breath = (ev.timestamp - active.timestamp).num_milliseconds() < ONE_BREATH_MS;
    !(one_breath && (goes_on || spoken_words(from_its_verb(&text)).first().is_some_and(|w| is_action(w))))
}

/// Nothing in these words asks for something, as far as the app can tell: "someone told me". A language it
/// does not know may still ask, so this alone never throws anything away.
pub(crate) fn asks_nothing(s: &str) -> bool {
    let text = to_matchable(s).replace(['?', '!'], ".");
    let padded = format!(" {text} ");
    !s.contains('?') && !is_correction(s) && !is_continue(s) && crate::lesson::word(s).is_none()
        && ![" can you ", " could you ", " please ", " i want ", " i need ", " help "].iter().any(|w| padded.contains(w))
        && !crate::commands::clauses(&format!("{text} ")).into_iter().map(from_its_verb)
            .any(|part| wants_an_answer(part) || spoken_words(part).first().is_some_and(|w| is_action(w)))
}

/// The start of a spoken sentence that may turn into another job. Nothing is done with it until the
/// sentence ends: "open my" is not enough to leave the running job, nor to change it.
pub(crate) fn waits_for_ending(active: &SteerEvent, ev: &SteerEvent) -> bool {
    if ev.source != SteerSource::VoicePartial
        || ev.is_final
        || same_sentence(active, ev)
        || is_bare_hold(&ev.text)
        || is_correction(&ev.text)
        || is_continue(&ev.text)
    {
        return false;
    }
    let mut whole = ev.clone();
    whole.is_final = true;
    if matches!(route(active, &whole), Some(Change::Interrupt(_))) {
        return !is_long_enough(ev);
    }
    // The running request still misses its own ending, and this is probably it.
    if active.session.is_some() && active.session == ev.session && unfinished_request(&active.text) {
        return false;
    }
    let text = to_matchable(&ev.text);
    let text = without_leads(without_leads(&text, FILLER_LEADS), &["and", "also"]);
    let first = without_leads(text, COMMAND_LEADS).split_whitespace().next().unwrap_or("");
    // A pause in the words, as after "and", is over with the next few. Beyond that it belongs to this job.
    JOB_VERBS.contains(&first) && ev.text.split_whitespace().count() < 14
}

/// A finished sentence that changes the work already planned, such as "make it red" or "but don't
/// send it". Steps planned before it are out of date. Added clauses such as "and use blue" are not,
/// and neither is the rest of the sentence the plan was made from.
pub(crate) fn revises_plan(planned_for: &SteerEvent, ev: &SteerEvent) -> bool {
    let same_utterance = ev.session.is_some()
        && ev.session == planned_for.session
        && ev.utterance.is_some()
        && ev.utterance == planned_for.utterance;
    if !ev.is_user_intent() || !ev.is_final || same_utterance {
        return false;
    }
    let raw = clean(&ev.text);
    let english = buadive_core::to_english(&raw);
    let mut text = english.as_deref().unwrap_or(&raw);
    while let Some(rest) = ["okay", "ok", "please", "uh", "um", "so", "well"].iter()
        .find_map(|lead| text.strip_prefix(lead).filter(|rest| rest.starts_with([' ', ','])))
    {
        text = rest.trim_start_matches([' ', ',']);
    }
    [
        "make it ", "make that ", "change it ", "change the ", "use ", "click use ", "like use ",
        "i meant ", "i mean ", "but ", "and don't ", "and do not ",
    ]
    .iter()
    .any(|start| text.starts_with(start))
}

pub(crate) fn route(active: &SteerEvent, ev: &SteerEvent) -> Option<Change> {
    if !ev.is_user_intent() {
        return None;
    }
    // The job that runs now waits until the shortcut is done.
    if ev.is_final && buadive_core::shortcuts::named(&ev.text).is_some() {
        return Some(Change::Interrupt(ev.clone()));
    }
    let raw = clean(&ev.text);
    let english = buadive_core::to_english(&raw);
    let mut text = english.as_deref().unwrap_or(&raw);
    loop {
        let before = text;
        for lead in [
            "please ",
            "okay ",
            "ok ",
            "alright ",
            "uh ",
            "um ",
            "so ",
            "well ",
            "no ",
            "bro ",
            "actually ",
            "actually, ",
            "wait, ",
        ] {
            if let Some(rest) = text.strip_prefix(lead) {
                text = rest.trim_start_matches([' ', ',']);
            }
        }
        if text == before {
            break;
        }
    }
    let text = text.strip_suffix(" please").unwrap_or(text);
    if matches!(
        text,
        "stop"
            | "cancel"
            | "abort"
            | "stop now"
            | "stop everything"
            | "cancel all"
            | "cancel everything"
            | "cancel all tasks"
            | "scratch everything"
    ) {
        return Some(Change::Stop);
    }
    for verb in [
        "scratch",
        "cancel",
        "drop",
        "forget",
        "skip",
        "don't do",
        "do not do",
        "don't resume",
    ] {
        if let Some(target) = text.strip_prefix(verb).and_then(|s| s.strip_prefix(' ')) {
            let target = target.strip_prefix("the ").unwrap_or(target);
            if matches!(target, "original task" | "first task") {
                return Some(Change::DropOriginal);
            }
            if matches!(
                target,
                "previous"
                    | "previous one"
                    | "previous task"
                    | "earlier task"
                    | "paused task"
                    | "last task"
                    | "old task"
            ) {
                return Some(Change::DropPrevious);
            }
        }
    }
    for phrase in [
        "scratch that",
        "scratch this",
        "cancel this",
        "cancel that",
        "forget that",
        "forget this",
        "don't do that",
        "do not do that",
        "don't do it",
        "do not do it",
        "don't do this",
        "cancel the current task",
        "never mind",
        "nevermind",
        "this is good enough",
        "that's good enough",
        "thats good enough",
    ] {
        if let Some(tail) = text.strip_prefix(phrase) {
            if !tail.is_empty() && !tail.starts_with([' ', ',', '.']) {
                continue;
            }
            let rest = tail.trim_start_matches([' ', ',', '.']);
            let rest = rest.strip_prefix("and ").or_else(|| rest.strip_prefix("и ")).unwrap_or(rest).trim();
            let rest_clean = rest
                .trim_start_matches("scratches ")
                .trim_start_matches("scratch ")
                .trim();
            let is_filler_tail = rest_clean.is_empty()
                || rest_clean.split_whitespace().all(|w| {
                    matches!(
                        w.trim_matches(|c: char| !c.is_alphanumeric()),
                        "task"
                            | "one"
                            | "anymore"
                            | "any"
                            | "more"
                            | "again"
                            | "now"
                            | "and"
                            | "uh"
                            | "um"
                            | "can"
                            | "could"
                            | "would"
                            | "you"
                            | "please"
                            | "okay"
                            | "ok"
                            | "so"
                            | "well"
                            | "bro"
                    )
                });
            if is_filler_tail {
                return Some(Change::Discard);
            }
            let mut next = ev.clone();
            // Keep the user's original casing for paths and text to type.
            if let Some(index) = ev.text.to_ascii_lowercase().rfind(rest_clean) {
                next.text = ev.text[index..].trim().to_owned();
            } else {
                next.text = rest_clean.to_owned();
            }
            next.word_count = next.text.split_whitespace().count();
            return Some(Change::Replace(next));
        }
    }
    // Mid-sentence self-reversal during streaming speech, e.g.
    // "Open Notepad and actually scratch that, open Calculator and compute 25 * 4"
    // CRITICAL: If we ALREADY replaced onto the post-reversal clause during an earlier
    // partial of this SAME utterance (`active` is already a prefix of `tail`), return None
    // so subsequent 3-word partials smoothly extend the task instead of restarting every 1.5s!
    if let Some(tail) = strip_mid_sentence_reversal(&ev.text) {
        if tail.is_empty() {
            return Some(Change::Discard);
        }
        let same_live_utterance = !active.is_final
            && active.session.is_some()
            && active.session == ev.session
            && active.utterance.is_some()
            && active.utterance == ev.utterance;
        if same_live_utterance {
            let active_norm = clean(&active.text);
            let tail_norm = clean(&tail);
            if !active_norm.is_empty()
                && (tail_norm == active_norm || tail_norm.starts_with(&active_norm))
            {
                return None;
            }
        }
        let mut next = ev.clone();
        next.text = tail;
        next.word_count = next.text.split_whitespace().count();
        return Some(Change::Replace(next));
    }
    // "Wait" on its own pauses the job, as a separate entry that the runtime answers with a hold.
    if ev.is_final && is_bare_hold(&ev.text) {
        return Some(Change::Interrupt(ev.clone()));
    }
    if same_sentence(active, ev)
        || (!active.is_final && active.session == ev.session && active.utterance == ev.utterance)
    {
        return None;
    }
    if text == clean(&active.text) || raw == clean(&active.text) {
        return None;
    }
    if is_continue(&ev.text) {
        return None;
    }
    // Half a sentence never switches jobs. See `waits_for_ending`.
    let unfinished_voice = ev.source == SteerSource::VoicePartial && !ev.is_final && !is_long_enough(ev);
    if opens_new_job(text) && !unfinished_voice {
        return Some(Change::Interrupt(ev.clone()));
    }
    // "use blue instead" changes one part. Replacing the goal would lose the rest of the request.
    if text.ends_with(" instead") || text.starts_with("instead ") {
        return None;
    }
    if [
        "okay now ",
        "okay, now ",
        "ok now ",
        "ok, now ",
        "now ",
        "i didn't say ",
        "i didnt say ",
        "no, not ",
        "no not ",
        "not the ",
        "no, close ",
        "no close ",
        "go back to ",
        "back to ",
        "return to ",
        "switch back to ",
        "switch to ",
        "why did you ",
        "please close this",
        "close this app",
        "close the desktop app",
    ]
    .iter()
    .any(|p| text.starts_with(p))
    {
        return Some(Change::Replace(ev.clone()));
    }
    if let Some(rest) = text
        .strip_prefix("also ")
        .or_else(|| text.strip_prefix("and "))
    {
        if ["open ", "launch ", "switch to ", "look up ", "search for "]
            .iter()
            .any(|prefix| rest.starts_with(prefix))
            && !unfinished_voice
        {
            return Some(Change::Interrupt(ev.clone()));
        }
    }
    if is_correction(&ev.text) {
        return None;
    }
    if active.session.is_some() && active.session == ev.session && unfinished_request(&active.text) {
        return None;
    }
    // Refinements and the next clause of a spoken command stay with the active goal.
    if [
        "and ",
        "then ",
        "also ",
        "with ",
        "but ",
        "make it ",
        "make that ",
        "change it ",
        "change the ",
        "use ",
        "click use ",
        "like use ",
        "no ",
        "no, ",
        "wait no",
        "i meant ",
        "i mean ",
        "actually, make ",
        "actually make ",
        "actually change ",
        "actually use ",
    ]
    .iter()
    .any(|s| text.starts_with(s))
        || matches!(
            text,
            "yes" | "no" | "ok" | "okay" | "continue" | "go ahead" | "yes please"
        )
    {
        return None;
    }
    let typed = matches!(ev.source, SteerSource::TextPartial | SteerSource::TextFinal);
    if complete_new_command(text, typed) && !unfinished_voice {
        return Some(Change::Interrupt(ev.clone()));
    }
    // When unsure it is the same job: a pause, a fragment or the next step.
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    fn voice(id: u64, s: &str) -> SteerEvent {
        SteerEvent::voice_final(s, s.split_whitespace().count())
            .in_session(8)
            .in_utterance(id)
    }

    #[test]
    fn distinguish_voice_and_keyboard_interruptions_from_live_edits() {
        let first = voice(1, "draw a house");
        let part = SteerEvent::voice_partial("open my file", "open my file", 3)
            .in_session(8)
            .in_utterance(2);
        // Half a sentence does not switch jobs. Its ending does.
        assert!(route(&first, &part).is_none() && waits_for_ending(&first, &part));
        assert!(matches!(route(&first, &voice(2, "open my file explorer")), Some(Change::Interrupt(_))));
        assert!(route(&part, &voice(2, "open my file explorer")).is_none());
        assert!(route(&first, &voice(2, "and add a chimney")).is_none());
        assert!(matches!(
            route(&first, &voice(2, "also open Blender")),
            Some(Change::Interrupt(_))
        ));
        assert!(matches!(
            route(&first, &voice(2, "scratch the first task")),
            Some(Change::DropOriginal)
        ));
        assert!(route(&first, &voice(2, "make it red")).is_none());
        assert!(route(&first, &voice(2, "Click use proper shapes")).is_none());
        assert!(route(&first, &SteerEvent::dom_change("scratch that")).is_none());
        assert!(matches!(
            route(&first, &SteerEvent::text_final("Open Calculator", 2)),
            Some(Change::Interrupt(_))
        ));
    }

    #[test]
    fn changes_revise_the_plan_but_added_clauses_do_not() {
        let first = voice(1, "draw a house");
        for text in ["Make it red.", "Okay use blue", "I meant the left one", "But don't send it", "and don't save it"] {
            assert!(revises_plan(&first, &voice(2, text)), "{text}");
            assert!(route(&first, &voice(2, text)).is_none(), "already handled: {text}");
        }
        for text in ["and use blue", "Then add a chimney", "also make it red", "with a door", "Okay.", "yes", "continue"] {
            assert!(!revises_plan(&first, &voice(2, text)), "{text}");
        }
        // The plan may start on the first words of a sentence. Its ending is not a change.
        let part = SteerEvent::voice_partial("use the pencil", "use the pencil", 3).in_session(8).in_utterance(1);
        assert!(!revises_plan(&part, &voice(1, "use the pencil and draw a house")));
        assert!(!revises_plan(&first, &SteerEvent::voice_partial("make it", "make it", 2).in_session(8).in_utterance(2)));
        assert!(revises_plan(&first, &SteerEvent::text_final("make it red", 3)));
    }

    #[test]
    fn arabic_follow_ups_reach_the_right_task() {
        let first = voice(1, "ارسم بيت");
        for text in ["اجعلها حمراء", "خليها زرقاء", "نعم", "كمل"] {
            assert!(route(&first, &voice(2, text)).is_none(), "{text}");
        }
        for text in ["افتح الحاسبة", "وافتح Blender"] {
            assert!(matches!(route(&first, &voice(2, text)), Some(Change::Interrupt(_))), "{text}");
        }
        assert!(matches!(route(&first, &voice(2, "انسى هذا")), Some(Change::Discard)));
        assert!(matches!(route(&first, &voice(2, "الغي المهمة السابقة")), Some(Change::DropPrevious)));
        assert!(matches!(route(&first, &voice(2, "وقف كل شيء")), Some(Change::Stop)));
        assert!(route(&voice(1, "ارسم"), &voice(2, "بيت عند البحر")).is_none());
    }

    #[test]
    fn indonesian_stop_phrases_reach_the_right_task() {
        let first = voice(1, "Gambar rumah");
        for text in ["Berhenti", "Batal", "Hentikan semuanya"] {
            assert!(matches!(route(&first, &voice(2, text)), Some(Change::Stop)), "{text}");
        }
        for text in ["Batalkan", "Gak jadi deh"] {
            assert!(matches!(route(&first, &voice(2, text)), Some(Change::Discard)), "{text}");
        }
        assert!(matches!(route(&first, &voice(2, "Batalkan tugas sebelumnya")), Some(Change::DropPrevious)));
        for text in ["Jangan berhenti", "Jangan tutup jendela ini", "Batalkan pesanan terakhir"] {
            assert!(!matches!(route(&first, &voice(2, text)),
                Some(Change::Stop | Change::Discard | Change::DropPrevious | Change::DropOriginal)), "{text}");
        }
    }

    #[test]
    fn russian_follow_ups_reach_the_right_task() {
        let first = voice(1, "Нарисуй дом");
        for text in ["И добавь трубу", "Сделай его красным", "Да", "Продолжай", "Нарисуй дом."] {
            assert!(route(&first, &voice(2, text)).is_none(), "{text}");
        }
        for text in ["Открой калькулятор", "Также открой Blender"] {
            assert!(matches!(route(&first, &voice(2, text)), Some(Change::Interrupt(_))), "{text}");
        }
        // "Don't close the window" limits the running job. It neither discards it nor starts another.
        assert!(route(&first, &voice(2, "Не надо закрывать окно")).is_none());
        assert!(matches!(route(&first, &voice(2, "Забудь об этом")), Some(Change::Discard)));
        assert!(matches!(route(&first, &voice(2, "Отмени предыдущую задачу")), Some(Change::DropPrevious)));
        assert!(matches!(route(&first, &voice(2, "Останови всё")), Some(Change::Stop)));
        let Some(Change::Replace(ev)) = route(&first, &voice(2, "Забудь это, открой Paint")) else { panic!() };
        assert_eq!(ev.text, "открой Paint");
        assert!(route(&voice(1, "Нарисуй"), &voice(2, "дом у озера")).is_none());
    }

    #[test]
    fn voice_pause_before_the_subject_does_not_push_a_task() {
        assert!(route(&voice(1,"Can you draw a"), &voice(2,"car like a")).is_none());
        assert!(route(&voice(2,"Can you draw a car like a"), &voice(3,"Lamborghini")).is_none());
        assert!(!unfinished_request("Draw a Lamborghini"));
    }

    #[test]
    fn corrections_and_sequential_now_commands_replace_instead_of_stacking_ghosts() {
        let active = voice(1, "open WhatsApp");
        for cmd in [
            "Okay, now go to LinkedIn",
            "Now can you open Saim chat",
            "I didn't say YouTube, I said WhatsApp",
            "No, not the app in the browser",
            "Go back to Dia",
            "Why did you open Chrome?",
            "Please close this app",
        ] {
            assert!(
                matches!(route(&active, &voice(2, cmd)), Some(Change::Replace(_))),
                "expected Replace for: {cmd}"
            );
        }
    }

    #[test]
    fn explicit_discards_do_not_resurrect_the_current_goal() {
        let first = voice(1, "draw a house");
        for phrase in ["scratch that", "don't do it anymore", "never mind"] {
            assert!(matches!(
                route(&first, &voice(2, phrase)),
                Some(Change::Discard)
            ));
        }
        assert!(matches!(
            route(&first, &voice(2, "don't do the previous task")),
            Some(Change::DropPrevious)
        ));
        assert!(matches!(
            route(&first, &voice(2, "stop everything")),
            Some(Change::Stop)
        ));
        let Some(Change::Replace(ev)) = route(&first, &voice(2, "Scratch that, open Paint")) else {
            panic!()
        };
        assert_eq!(ev.text, "open Paint");

        // Filler-prefixed discards with dangling filler tails MUST discard cleanly (never stack zombies!)
        assert!(matches!(
            route(&first, &voice(2, "Okay okay scratch this uh can you")),
            Some(Change::Discard)
        ));
        assert!(matches!(
            route(&first, &voice(2, "Okay this is good enough")),
            Some(Change::Discard)
        ));
        let Some(Change::Replace(ev2)) = route(
            &first,
            &voice(2, "Okay this is good enough can you open my LinkedIn"),
        ) else {
            panic!("expected Replace after good-enough transition")
        };
        assert_eq!(ev2.text, "can you open my LinkedIn");
    }

    #[test]
    fn mid_sentence_scratch_that_replaces_once_then_extends_without_restarting() {
        let orig = SteerEvent::voice_partial("Then on scratch", "Then on scratch", 3)
            .in_session(9)
            .in_utterance(4);
        let first_rev = SteerEvent::voice_partial(
            "Then on scratch that, can you? Okay, can you?",
            "that, can you? Okay, can you?",
            9,
        )
        .in_session(9)
        .in_utterance(4);
        let Some(Change::Replace(active_after_rev)) = route(&orig, &first_rev) else {
            panic!("first scratch-that partial should Replace once");
        };
        assert_eq!(active_after_rev.text, "can you? Okay, can you?");

        // Subsequent 3-word partials of the SAME utterance must return None (extend in place),
        // NOT Change::Replace again (which previously cancelled Docs launch for 12 seconds!).
        let next_part = SteerEvent::voice_partial(
            "Then on scratch that, can you? Okay, can you? Open docs and",
            "Open docs and",
            12,
        )
        .in_session(9)
        .in_utterance(4);
        assert!(route(&active_after_rev, &next_part).is_none());
    }

    #[test]
    fn pauses_and_fragments_stay_in_the_same_job() {
        for (job, said) in [
            ("Okay, can you help me? Um", "to change the theme"),
            ("change the theme", "in personalization, uh,"),
            ("go to", "Go, go Google."),
            ("look for that repo", "Let me say"),
            ("open the first one", "Let's go down."),
            ("play that video", "うん。"),
            ("play that video", "Okay, reduce the volume"),
            ("open the chat", "Thank you."),
            ("calculate fifty seven times", "eight"),
            ("play take one", "No wait, take three"),
            ("write the email", "Um"),
            // Not from the list the rules were written with.
            ("find a train to Lyon", "the cheapest, early morning"),
            ("open YouTube", "search for jazz piano"),
            ("open YouTube", "open the second result"),
            ("compare two laptops", "can you scroll a bit"),
            ("compare two laptops", "no, open Notepad"),
            ("compare two laptops", "actually open Notepad"),
            ("compare two laptops", "use the cheaper pair instead"),
            ("compare two laptops", "check if they are in stock"),
        ] {
            assert!(route(&voice(1, job), &voice(2, said)).is_none(), "{job} / {said}");
        }
        assert!(matches!(route(&voice(1, "play take one"), &voice(2, "stop")), Some(Change::Stop)));
    }

    #[test]
    fn clear_openers_and_complete_commands_start_a_new_job() {
        for said in [
            "in the meantime find me a flight to Rome",
            "new task, open my email",
            "Okay, separately, what is the weather",
            "While that's loading, play some music",
            "can you open Calculator",
            "Check the second invoice",
            "remind me that the rent is due",
        ] {
            assert!(matches!(route(&voice(1, "build the report"), &voice(2, said)), Some(Change::Interrupt(_))), "{said}");
        }
        // Typed text is complete, so more verbs count.
        let typed = SteerEvent::text_final("find a flight to Rome", 5);
        assert!(matches!(route(&voice(1, "build the report"), &typed), Some(Change::Interrupt(_))));
        assert!(route(&voice(1, "build the report"), &voice(2, "find a flight to Rome")).is_none());
        // The words after a bare opener belong to it.
        assert!(route(&voice(1, "New task."), &voice(2, "open my email")).is_none());
        assert!(route(&voice(1, "build the report"), &voice(2, "while you're at it, make it shorter")).is_none());
    }

    #[test]
    fn half_heard_commands_wait_for_the_end_of_the_sentence() {
        let first = voice(1, "draw a house");
        let part = |s: &str| SteerEvent::voice_partial(s, s, s.split_whitespace().count()).in_session(8).in_utterance(2);
        for said in ["open Calculator", "can you check the", "Okay, also open Blender", "in the meantime find", "launch my mail"] {
            assert!(route(&first, &part(said)).is_none() && waits_for_ending(&first, &part(said)), "{said}");
        }
        for said in ["make it red", "and add a chimney", "with a blue door", "no, open Notepad", "scratch that", "stop", "wait"] {
            assert!(!waits_for_ending(&first, &part(said)), "{said}");
        }
        // A long one does not wait. It becomes the job while the user is still speaking, and grows.
        let long = part("open Spotify and play Sheep and then stop");
        assert!(!waits_for_ending(&first, &long));
        assert!(waits_for_ending(&first, &part("open Spotify and play Sheep and then")), "a moment longer");
        let Some(Change::Interrupt(next)) = route(&first, &long) else { panic!("not a new job") };
        assert!(!next.is_final);
        assert!(route(&next, &part("open Spotify and play Sheep and then stop it and open Chrome")).is_none());
        // Stop and discard act at once, even half-heard.
        assert!(matches!(route(&first, &part("stop")), Some(Change::Stop)));
        assert!(matches!(route(&first, &part("scratch that")), Some(Change::Discard)));
        // Typed text and finished speech never wait, nor does the ending of an unfinished request.
        assert!(!waits_for_ending(&first, &voice(2, "open Calculator")));
        assert!(!waits_for_ending(&first, &SteerEvent::text_partial("open Calculator", "open Calculator", 2)));
        assert!(!waits_for_ending(&voice(1, "can you"), &part("open Calculator")));
        // More words of a sentence that already became the job extend it.
        assert!(route(&voice(2, "open Calculator"), &voice(2, "open Calculator and add two numbers")).is_none());
    }

    #[test]
    fn continue_never_starts_a_new_job() {
        let first = voice(1, "build the report");
        for said in ["continue", "Go on.", "keep going", "Okay, continue with the next part", "yes, go ahead", "now carry on"] {
            let typed = SteerEvent::text_final(said, 2);
            assert!(is_continue(said), "{said}");
            assert!(route(&first, &voice(2, said)).is_none() && route(&first, &typed).is_none(), "{said}");
            assert!(!starts_new_job(&typed), "{said}");
        }
        assert!(!is_continue("go on YouTube") && !is_continue("open Calculator"));
    }

    #[test]
    fn a_finished_wait_holds_but_wait_with_a_change_corrects() {
        let first = voice(1, "draw a house");
        assert!(matches!(route(&first, &voice(2, "Wait.")), Some(Change::Interrupt(_))));
        assert!(route(&first, &voice(2, "Wait, make the door green")).is_none());
        let part = SteerEvent::voice_partial("No wait", "No wait", 2).in_session(8).in_utterance(2);
        assert!(route(&first, &part).is_none());
        assert!(is_noise("draw a house", &part));
    }

    #[test]
    fn only_real_discards_clear_the_request() {
        for text in ["never mind", "Okay, scratch that.", "actually forget that", "cancel that, open Paint"] {
            assert!(is_discard(text), "{text}");
        }
        for text in ["actually make it Saturday", "no, the left one", "instead use blue", "cancel the second order"] {
            assert!(!is_discard(text), "{text}");
        }
        assert!(is_correction("Okay, actually make it Saturday") && is_correction("Make it green instead."));
        assert!(!is_correction("note the price") && !is_correction("and add a chimney"));
    }

    #[test]
    fn sounds_never_start_a_job() {
        for text in ["Mm-hmm.", "Mhm", "Uh-huh.", "Hmm", "um, so", "Hold on.", "Wait", "...", "S", "Thank you.", "Asante sana."] {
            assert!(is_only_noise(&voice(1, text)), "{text}");
        }
        for text in ["Okay.", "Yes", "no", "yeah", "Hello", "Hmm, open YouTube", "wait for the page", "hold on to that file"] {
            assert!(!is_only_noise(&voice(1, text)), "{text}");
        }
        assert!(!is_only_noise(&SteerEvent::text_final("hmm", 1)));
    }

    #[test]
    fn filler_is_noise_unless_it_is_dictated_or_typed() {
        for text in ["Um", "Mm-hmm.", "うん。", "Thank you.", "okay so um", "..."] {
            assert!(is_noise("draw a house", &voice(2, text)), "{text}");
        }
        for text in ["okay", "yes", "eight", "um, the blue one"] {
            assert!(!is_noise("draw a house", &voice(2, text)), "{text}");
        }
        assert!(!is_noise("open the chat and reply", &voice(2, "Thank you.")));
        assert!(!is_noise("draw a house", &SteerEvent::text_final("thanks", 1)));
    }

    #[test]
    fn half_a_sentence_counts_only_what_can_be_done_already() {
        for (said, count) in [
            ("open", 0),
            ("open youtube and", 1),
            ("open youtube and play", 1),
            ("open youtube and play the", 1),
            ("open youtube and play despacito", 2),
            ("what does this", 0),
            ("explain to me this", 0),
            ("how do I open the settings and click the button", 0),
            ("umm so", 0),
            ("tell Ana that I am", 0),
            ("tell Ana that I am late and I will", 0),
            ("tell Ana that I am late and open the calculator", 2),
            ("find me a ferry to", 0),
            ("Find me a ferry to Zanzibar and I'll tell Anna", 1),
            ("my name is Ana, can you open Spotify and", 1),
            ("Okay so my name is Ana can you open Spotify", 1),
            ("click this", 0),
            ("click this and", 1),
            ("pause and open Spotify", 2),
            ("fungua youtube na", 0),
            ("fungua youtube halafu", 1),
            ("open youtube. Correction (newer words win): actually open Spotify", 2),
        ] {
            assert_eq!(finished_requests(said).len(), count, "{said}");
        }
        assert!(finished_requests("open youtube and")[0].starts_with("open youtube"));
        assert!(only_opens(&finished_requests("open youtube and play")));
        assert!(!only_opens(&finished_requests("open youtube and play despacito")));
        assert!(!only_opens(&finished_requests("what does this")));
    }

    #[test]
    fn more_words_after_a_pause_continue_the_question() {
        let asked = voice(1, "What does this button do");
        for said in ["and why is it red", "in the second window", "when I press it"] {
            assert!(goes_on_asking(&asked, &voice(2, said)), "{said}");
        }
        for said in ["um", "thank you", "okay", "click the second one"] {
            assert!(!goes_on_asking(&asked, &voice(2, said)), "{said}");
        }
        assert!(!goes_on_asking(&asked, &voice(1, "What does this button do here")), "the same sentence");
        assert!(!goes_on_asking(&voice(1, "open the calculator"), &voice(2, "and the red one")));
    }

    #[test]
    fn unfinished_and_finished_sentences_are_told_apart() {
        for text in [
            "search for the", "go to", "send a mail with", "open YouTube and", "make a folder called", "I want",
            "Okay, can you", "calculate fifty seven times", "write a letter to my", "open Paint, then", "so I was thinking...",
        ] {
            assert!(unfinished_request(text), "{text}");
        }
        for text in [
            "turn it on", "log in", "open Disney Plus", "press enter three times", "what is this for",
            "what does it look like", "draw a house", "open Calculator.", "scroll down", "click that", "save the file",
        ] {
            assert!(!unfinished_request(text), "{text}");
        }
    }
}
