//! One plan step that does the same steps for each entry of a list, so many similar things need one AI turn.
//! It is written out in full before anything runs, so every check sees the real steps.

use anyhow::{anyhow, bail, ensure, Result};
use buadive_providers::PlannedStep;
use serde_json::{Map, Value};

const MOST_ENTRIES: usize = 60;
const MOST_STEPS: usize = 200;
/// The tools read these as text only, so a number put there becomes text.
const TEXT_ARGS: &[&str] = &["text", "name", "id", "keys", "url"];

/// Replaces each repeat step by its filled-in steps, in order. A plan without one is left as it is.
/// The errors are written for the AI.
pub fn expand(steps: Vec<PlannedStep>) -> Result<Vec<PlannedStep>> {
    if !steps.iter().any(|s| is_repeat(&s.tool)) {
        return Ok(steps);
    }
    let mut out = Vec::new();
    for step in steps {
        if is_repeat(&step.tool) {
            write_out(&step.args, &mut out)?;
        } else {
            out.push(step);
            check_total(out.len())?;
        }
    }
    Ok(out)
}

fn is_repeat(tool: &str) -> bool {
    tool.trim() == "repeat"
}

fn check_total(steps: usize) -> Result<()> {
    ensure!(steps <= MOST_STEPS, "The plan has {steps} steps with repeat filled in, the limit is {MOST_STEPS}. Do a part of the list first.");
    Ok(())
}

fn write_out(args: &Value, out: &mut Vec<PlannedStep>) -> Result<()> {
    let list = |key: &str| {
        args.get(key)
            .and_then(Value::as_array)
            .filter(|l| !l.is_empty())
            .ok_or_else(|| anyhow!("repeat needs a list \"{key}\" in its args that is not empty."))
    };
    let (entries, steps) = (list("for")?, list("do")?);
    ensure!(
        entries.len() <= MOST_ENTRIES,
        "repeat has {} entries, the limit is {MOST_ENTRIES}. Do a part of the list first.",
        entries.len()
    );
    check_total(out.len() + entries.len() * steps.len())?;
    for (at, x) in entries.iter().enumerate() {
        let n = at + 1;
        ensure!(!x.is_null() && !x.is_array(), "Entry {n} of \"for\" must be text or an object.");
        for step in steps {
            out.push(fill_step(step, x, n)?);
        }
    }
    Ok(())
}

fn fill_step(step: &Value, x: &Value, n: usize) -> Result<PlannedStep> {
    let filled = fill(step, None, x, n)?;
    let tool = filled.get("tool").and_then(Value::as_str).unwrap_or("").trim().to_string();
    ensure!(!tool.is_empty(), "Each step in \"do\" must be {{\"tool\":\"..\",\"args\":{{..}}}}.");
    ensure!(!is_repeat(&tool), "A repeat cannot be inside a repeat. Write one list with all entries.");
    ensure!(tool != "done", "\"done\" cannot be inside a repeat. Put it after the repeat.");
    let args = match filled.get("args") {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(args @ Value::Object(_)) => args.clone(),
        Some(_) => bail!("The args of \"{tool}\" in \"do\" must be an object."),
    };
    Ok(PlannedStep { tool, args })
}

/// `key` is the argument the value belongs to.
fn fill(value: &Value, key: Option<&str>, x: &Value, n: usize) -> Result<Value> {
    Ok(match value {
        Value::String(text) => fill_text(text, key, x, n)?,
        Value::Array(list) => Value::Array(list.iter().map(|v| fill(v, key, x, n)).collect::<Result<Vec<_>>>()?),
        Value::Object(map) => {
            let mut filled = Map::new();
            for (k, v) in map {
                filled.insert(k.clone(), fill(v, Some(k.as_str()), x, n)?);
            }
            Value::Object(filled)
        }
        other => other.clone(),
    })
}

/// What was filled in is not searched again, so an entry may hold any text.
fn fill_text(text: &str, key: Option<&str>, x: &Value, n: usize) -> Result<Value> {
    if let Some(name) = text.strip_prefix('{').and_then(|t| t.strip_suffix('}')).filter(|t| is_placeholder(t)) {
        let value = look_up(name, x, n)?;
        let as_text = key.is_some_and(|k| TEXT_ARGS.contains(&k)) && (value.is_number() || value.is_boolean());
        return Ok(if as_text { Value::String(value.to_string()) } else { value });
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find(['{', '}']) {
            Some(end) if after[end..].starts_with('}') && is_placeholder(&after[..end]) => {
                let name = &after[..end];
                match look_up(name, x, n)? {
                    Value::String(s) => out.push_str(&s),
                    v @ (Value::Number(_) | Value::Bool(_)) => out.push_str(&v.to_string()),
                    _ => bail!("{{{name}}} in entry {n} of \"for\" is not text, so it cannot stand inside other text."),
                }
                rest = &after[end + 1..];
            }
            // Just a brace, as in code.
            _ => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Ok(Value::String(out))
}

/// `{word}` is taken for a placeholder, `{ a: 1 }` and `{}` are not.
fn is_placeholder(name: &str) -> bool {
    if name.contains(['{', '}']) {
        return false;
    }
    name.starts_with("x.")
        || (name.starts_with(|c: char| c.is_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.')))
}

fn look_up(name: &str, x: &Value, n: usize) -> Result<Value> {
    if name == "n" {
        return Ok(Value::from(n));
    }
    if name == "x" {
        ensure!(!x.is_object(), "Entry {n} of \"for\" is an object, so write {{x.key}} instead of {{x}}.");
        return Ok(x.clone());
    }
    let Some(key) = name.strip_prefix("x.") else {
        bail!("Unknown {{{name}}} in repeat. Use {{x}}, {{x.key}} or {{n}}. Text with such braces goes in the \"for\" entries.");
    };
    ensure!(x.is_object(), "Entry {n} of \"for\" is not an object, so write {{x}} instead of {{{name}}}.");
    x.get(key).cloned().ok_or_else(|| anyhow!("Entry {n} of \"for\" has no \"{key}\"."))
}

#[cfg(test)]
mod tests {
    use super::*;
    use buadive_providers::is_consequential_step;
    use serde_json::json;

    fn step(tool: &str, args: Value) -> PlannedStep {
        PlannedStep { tool: tool.into(), args }
    }

    fn repeat(entries: Value, steps: Value) -> Vec<PlannedStep> {
        vec![step("repeat", json!({"for": entries, "do": steps}))]
    }

    fn error(steps: Vec<PlannedStep>) -> String {
        expand(steps).unwrap_err().to_string()
    }

    #[test]
    fn writes_the_steps_out_in_order_between_the_others() {
        let mut plan = vec![step("open_app", json!({"app": "notepad"}))];
        plan.extend(repeat(json!(["a", "b"]), json!([
            {"tool": "click", "args": {"name": "Add {x}"}},
            {"tool": "type_text", "args": {"text": "{n}. {x}"}}
        ])));
        plan.push(step("done", json!({"summary": "ok"})));
        assert_eq!(expand(plan).unwrap(), vec![
            step("open_app", json!({"app": "notepad"})),
            step("click", json!({"name": "Add a"})),
            step("type_text", json!({"text": "1. a"})),
            step("click", json!({"name": "Add b"})),
            step("type_text", json!({"text": "2. b"})),
            step("done", json!({"summary": "ok"})),
        ]);
    }

    #[test]
    fn a_plan_without_repeat_is_not_touched() {
        let plan = vec![step("type_text", json!({"text": "{x} {foo}"})); 300];
        assert_eq!(expand(plan.clone()).unwrap(), plan);
    }

    #[test]
    fn a_value_that_is_only_a_placeholder_keeps_its_type() {
        let plan = repeat(
            json!([{"at": 5, "enter": true, "all": ["p", "q"]}]),
            json!([{"tool": "t", "args": {"x": "{x.at}", "e": "{x.enter}", "l": "{x.all}", "deep": [{"n": "{n}"}], "text": "{n}", "id": "e{x.at}"}}]),
        );
        assert_eq!(expand(plan).unwrap()[0].args,
            json!({"x": 5, "e": true, "l": ["p", "q"], "deep": [{"n": 1}], "text": "1", "id": "e5"}));
    }

    #[test]
    fn other_braces_stay_and_filled_text_is_not_filled_again() {
        let plan = repeat(json!(["{n} {foo}"]), json!([{"tool": "type_text", "args": {"text": "{} { a: 1 } {{x}} {é"}}]));
        assert_eq!(expand(plan).unwrap()[0].args["text"], "{} { a: 1 } {{n} {foo}} {é");
    }

    #[test]
    fn missing_args_become_an_empty_object() {
        assert_eq!(expand(repeat(json!(["a"]), json!([{"tool": "inspect"}]))).unwrap(), vec![step("inspect", json!({}))]);
    }

    #[test]
    fn sending_and_deleting_are_still_noticed() {
        let plan = repeat(
            json!([{"b": "Send", "enter": true}, {"b": "Delete file", "enter": true}]),
            json!([
                {"tool": "click", "args": {"name": "{x.b}"}},
                {"tool": "type_text", "args": {"name": "Message", "text": "hi", "press_enter": "{x.enter}"}}
            ]),
        );
        let steps = expand(plan).unwrap();
        assert_eq!(steps.len(), 4);
        assert!(steps.iter().all(|s| is_consequential_step(&s.tool, &s.args)));
    }

    #[test]
    fn mistakes_are_explained() {
        let one = |text: &str| json!([{"tool": "type_text", "args": {"text": text}}]);
        assert!(error(repeat(json!(["a"]), one("{y}"))).contains("Unknown {y}"));
        assert!(error(repeat(json!([{"a": 1}]), one("{x}"))).contains("{x.key}"));
        assert!(error(repeat(json!(["a"]), one("{x.a}"))).contains("not an object"));
        assert!(error(repeat(json!([{"a": 1}, {"b": 1}]), one("{x.a}"))).contains("Entry 2 of \"for\" has no \"a\""));
        assert!(error(repeat(json!([{"a": [1]}]), one("see {x.a}"))).contains("not text"));
        assert!(error(repeat(json!([null]), one("a"))).contains("Entry 1"));
        assert!(error(repeat(json!([]), one("a"))).contains("\"for\""));
        assert!(error(repeat(json!(["a"]), json!([]))).contains("\"do\""));
        assert!(error(repeat(json!(["a"]), json!(["click"]))).contains("\"tool\""));
        assert!(error(repeat(json!(["a"]), json!([{"tool": "click", "args": "a"}]))).contains("must be an object"));
        assert!(error(repeat(json!(["a"]), json!([{"tool": "done"}]))).contains("after the repeat"));
        assert!(error(vec![step("repeat", Value::Null)]).contains("\"for\""));
    }

    #[test]
    fn no_repeat_inside_repeat_even_when_filled_in() {
        assert!(error(repeat(json!(["a"]), json!([{"tool": "repeat", "args": {}}]))).contains("inside a repeat"));
        assert!(error(repeat(json!(["repeat"]), json!([{"tool": "{x}", "args": {}}]))).contains("inside a repeat"));
    }

    #[test]
    fn limits_hold() {
        let wait = json!({"tool": "wait", "args": {}});
        let list = |n: usize| json!(vec!["a"; n]);
        assert_eq!(expand(repeat(list(60), json!([wait]))).unwrap().len(), 60);
        assert!(error(repeat(list(61), json!([wait]))).contains("61 entries"));
        assert_eq!(expand(repeat(list(50), json!(vec![wait.clone(); 4]))).unwrap().len(), 200);
        let mut plan = repeat(list(50), json!(vec![wait.clone(); 4]));
        plan.push(step("done", json!({})));
        assert!(error(plan).contains("201 steps"));
    }
}
