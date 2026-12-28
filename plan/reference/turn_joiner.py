"""Decide what a new piece of speech means for the job already running.

BUADive's rule: anything not starting with "and/then/make it..." is a NEW job.
This rule: speech continues the same job unless it clearly starts another one.

  python turn_joiner.py        runs the checks
"""
import re

FILLER = {"uh", "um", "hmm", "mm-hmm", "mhm", "okay", "ok", "so", "well", "please", "bro", "right", "yeah"}
VERBS = set("""open close play pause stop search find go scroll click type write send change make create delete move
drag copy paste mute reduce increase turn show tell calculate look read start launch switch download save
rename draw book reply call check""".split())
# A sentence ending like this is not finished: keep listening, do not act.
DANGLING = re.compile(
    r"(?:\b(?:a|an|the|to|of|in|on|at|for|with|and|or|then|that|my|your|its|is|it's|by|times|plus|minus|"
    r"called|like|because|if|uh|um|can you|could you|i want|i need|let me say)|\.\.\.|,)$", re.I)
NEW_JOB = re.compile(r"^(?:new task|next task|another thing|something else|separately|in the meantime|while (?:you|that))\b", re.I)
FIX = re.compile(r"^(?:no|wait|actually|i mean|i meant|not |instead|sorry|scratch that|don't|do not)\b", re.I)
STOP = re.compile(r"^(?:stop|cancel|abort)(?: (?:it|that|everything|now|all))?$", re.I)
CHAT = re.compile(r"^(?:thank you|thanks|bye|can you hear me|hello|hi|cool|nice|awesome|perfect|great)$", re.I)


def words(text):
    return re.findall(r"[^\W_]+(?:['’-][^\W_]+)*", text.lower())


def wrong_language(text, allowed=("latin",)):
    """Speech recogniser drifted into another script, e.g. a cough heard as Japanese."""
    letters = [c for c in text if c.isalpha()]
    return bool(letters) and "latin" in allowed and sum(ord(c) > 0x24F for c in letters) > len(letters) / 2


def core(text):
    w = words(text)
    while w and w[0] in FILLER:
        w.pop(0)
    if w[:2] in (["can", "you"], ["could", "you"], ["will", "you"]):
        w = w[2:]
    return w


def decide(new, job_text="", gap_s=1.0, job_running=True):
    """Return one of: ignore, stop, chat, wait, fix, continue, new."""
    text = new.strip()
    bare = text.strip(" .!?,")
    w = core(text)
    if not words(text) or wrong_language(text):
        return "ignore"
    if STOP.match(bare):
        return "stop"
    if CHAT.match(bare):
        return "chat"
    if not w:
        return "ignore"
    if not job_running:
        return "wait" if DANGLING.search(bare if not text.endswith("...") else text) else "new"
    if NEW_JOB.match(" ".join(w)):
        return "new"
    if FIX.match(bare):
        return "fix"
    unfinished = bool(DANGLING.search(job_text.strip().rstrip(".!?") if not job_text.strip().endswith("...") else job_text.strip()))
    if unfinished or gap_s < 2.5:
        return "continue"
    # After a real pause, a full command is a further step; it is queued in the same job, never replaces it.
    return "continue" if w[0] in VERBS or len(w) < 6 else "new"


def buadive_rule(new):
    """Simplified copy of the final fallback in BUADive's agenda.rs route()."""
    t = new.strip().lower().rstrip(".!?,")
    for lead in ("please ", "okay ", "ok ", "uh ", "um ", "so ", "well ", "bro "):
        t = t.removeprefix(lead).lstrip(" ,")
    if t in ("stop", "cancel", "abort", "stop now", "stop everything", "cancel everything"):
        return "stop"
    starts = ("and ", "then ", "also ", "with ", "but ", "make it ", "make that ", "change it ", "change the ",
              "use ", "no ", "no, ", "wait no", "i meant ", "i mean ")
    if t.startswith(starts) or t in ("yes", "no", "ok", "okay", "continue", "go ahead", "yes please"):
        return "continue"
    return "new"


# (job so far, new speech, pause in seconds, acceptable answers). Invented wording, same shapes as real failures.
SHAPES = [
    ("Okay, can you help me? Um", "to change the theme", 1.0, {"continue"}),
    ("change the theme", "in personalization, uh,", 1.5, {"continue"}),
    ("go to", "Go, go Google.", 2.0, {"continue"}),
    ("look for that repo", "Let me say", 2.0, {"continue", "wait"}),
    ("open the first one", "Let's go down.", 5.0, {"continue"}),
    ("play that video", "うん。", 8.0, {"ignore"}),
    ("play that video", "Okay, reduce the volume", 6.0, {"continue"}),
    ("open the chat", "Thank you.", 9.0, {"chat"}),
    ("calculate fifty seven times", "eight", 7.0, {"continue"}),
    ("play take one", "No wait, take three", 1.0, {"fix"}),
    ("play take one", "stop", 1.0, {"stop"}),
    ("build the report", "in the meantime find me a flight to Rome", 9.0, {"new"}),
    ("build the report", "new task, open my email", 9.0, {"new"}),
    ("write the email", "Um", 3.0, {"ignore"}),
]


def main():
    ok = old = 0
    for job, new, gap, want in SHAPES:
        got, was = decide(new, job, gap), buadive_rule(new)
        good = got in want
        ok += good
        old += was in want
        print(f"{'ok ' if good else 'BAD'} {new[:42]!r:46} ours={got:9} buadive={was}")
    print(f"\nours {ok}/{len(SHAPES)}, BUADive's rule {old}/{len(SHAPES)}")
    return ok == len(SHAPES)


if __name__ == "__main__":
    raise SystemExit(0 if main() else 1)
