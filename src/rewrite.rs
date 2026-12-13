//! Rewriting the text selected in another app: select a paragraph, open the
//! launcher, type `fix` (or `shorter`, `formal`, `translate to german`,
//! `make it friendlier`…) and Enter. The model's answer replaces the
//! selection when Enter is pressed again.

/// Longest selection offered for rewriting, in characters.
pub const MAX_CHARS: usize = 20_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Rewrite {
    /// What the row and the conversation say, e.g. "Fix spelling and grammar".
    pub title: String,
    /// What the model is told to do with the text.
    pub instruction: String,
}

impl Rewrite {
    fn new(title: &str, instruction: &str) -> Self {
        Self {
            title: title.to_string(),
            instruction: instruction.to_string(),
        }
    }
}

/// Words that may follow a verb without changing it: "fix it", "shorten this".
fn strip_object(rest: &str) -> &str {
    for object in [
        "it",
        "this",
        "that",
        "the text",
        "the selection",
        "selection",
    ] {
        if let Some(after) = rest.strip_prefix(object) {
            if after.is_empty() || after.starts_with(' ') {
                return after.trim_start();
            }
        }
    }
    rest
}

fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// A language named or coded in `text` ("german", "de"), as a name.
fn language(text: &str) -> Option<String> {
    let text = text.trim();
    let text = ["to ", "into ", "in "]
        .iter()
        .find_map(|p| text.strip_prefix(p))
        .unwrap_or(text)
        .trim();
    if text.is_empty() || text.contains(' ') {
        return None;
    }
    crate::search::language_by_name_or_code(text).map(|name| capitalized(&name))
}

/// The rewrite a typed request asks for, if it is one.
pub fn parse(query: &str) -> Option<Rewrite> {
    let lower = query.trim().to_lowercase();
    let lower = lower.trim_end_matches(['.', '!']);
    let (verb, rest) = lower.split_once(' ').unwrap_or((lower, ""));
    let rest = strip_object(rest.trim());

    const FIX: &str = "Fix the spelling, grammar and punctuation. Change nothing else: keep \
                       the wording, tone, language and formatting.";
    match (verb, rest) {
        ("fix" | "proofread" | "spellcheck" | "correct", "")
        | ("fix" | "correct", "grammar" | "spelling" | "typos" | "the grammar" | "the spelling")
        | ("grammar" | "spelling" | "typos", "") => {
            Some(Rewrite::new("Fix spelling and grammar", FIX))
        }
        ("improve" | "polish" | "rewrite" | "rephrase" | "reword", "") => Some(Rewrite::new(
            "Improve the writing",
            "Rewrite it to read clearly and naturally. Keep the meaning, the language and \
             the tone.",
        )),
        ("shorten" | "shorter" | "condense" | "concise" | "tldr", "") => Some(Rewrite::new(
            "Make it shorter",
            "Make it shorter and more concise. Keep what matters, the language and the tone.",
        )),
        ("expand" | "longer" | "elaborate", "") => Some(Rewrite::new(
            "Make it longer",
            "Expand it with a little more detail. Keep the language and the tone.",
        )),
        ("formal" | "professional", "") => Some(Rewrite::new(
            "Make it more formal",
            "Rewrite it in a more formal, professional tone. Keep the meaning and the language.",
        )),
        ("casual" | "friendly" | "friendlier" | "informal", "") => Some(Rewrite::new(
            "Make it more casual",
            "Rewrite it in a more casual, friendly tone. Keep the meaning and the language.",
        )),
        ("translate", "") => Some(translate("English")),
        ("translate" | "tr", rest) => language(rest).map(|name| translate(&name)),
        ("rewrite" | "rephrase", rest) => {
            // "rewrite as a tweet", "rewrite in plain words"
            let how = rest.trim();
            Some(Rewrite::new(
                &format!("Rewrite {}", how),
                &format!(
                    "Rewrite it {}. Keep the language unless told otherwise.",
                    how
                ),
            ))
        }
        ("make", _) => {
            // "make it friendlier", "make this a bullet list"
            let after = lower["make".len()..].trim_start();
            let how = strip_object(after);
            if how.is_empty() || how.len() == after.len() {
                return None;
            }
            Some(Rewrite::new(
                &format!("Make it {}", how),
                &format!("Make it {}. Keep the language unless told otherwise.", how),
            ))
        }
        _ => None,
    }
}

fn translate(language: &str) -> Rewrite {
    Rewrite::new(
        &format!("Translate into {}", language),
        &format!(
            "Translate it into {}. Keep the meaning, the tone and the formatting.",
            language
        ),
    )
}

/// The message sent to the model.
pub fn prompt(rewrite: &Rewrite, text: &str) -> String {
    format!(
        "{}\n\nReply with only the resulting text, ready to paste in place of the \
         original: no introduction, no explanation, no quotes around it, and no code \
         fence unless the original is one. Keep its line breaks. Return the whole text, \
         however long: the usual brevity rule does not apply here.\n\nThe text:\n\"\"\"\n{}\n\"\"\"",
        rewrite.instruction,
        text.trim()
    )
}

/// A follow-up in a rewrite conversation ("even shorter").
pub fn follow_up(question: &str) -> String {
    format!(
        "{}\n\n(Again reply with only the whole resulting text.)",
        question.trim()
    )
}

/// The answer as it should replace `original`: without wrappers the model
/// added, and with the original's surrounding blank space (a selected
/// line often ends in a line break).
pub fn clean(answer: &str, original: &str) -> String {
    let mut text = answer.trim();
    if !original.contains("```") && text.starts_with("```") && text.ends_with("```") {
        let inner = &text[3..text.len() - 3];
        // Drop the language tag on the opening line.
        text = inner
            .split_once('\n')
            .map(|(_, body)| body)
            .unwrap_or(inner)
            .trim();
    }
    let core = original.trim();
    for (open, close) in [('"', '"'), ('“', '”'), ('\'', '\''), ('«', '»')] {
        let wrapped = text.starts_with(open) && text.ends_with(close) && text.chars().count() > 1;
        if wrapped && !(core.starts_with(open) && core.ends_with(close)) {
            text = text[open.len_utf8()..text.len() - close.len_utf8()].trim();
            break;
        }
    }
    let lead = &original[..original.len() - original.trim_start().len()];
    let tail = &original[original.trim_end().len()..];
    format!("{}{}{}", lead, text, tail)
}

/// The selection, shortened to one line for a row.
pub fn preview(text: &str) -> String {
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    const MAX: usize = 60;
    if one_line.chars().count() > MAX {
        let cut: String = one_line.chars().take(MAX).collect();
        format!("“{}…”", cut.trim_end())
    } else {
        format!("“{}”", one_line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn title(query: &str) -> Option<String> {
        parse(query).map(|r| r.title)
    }

    #[test]
    fn verbs_name_their_rewrite() {
        assert_eq!(title("fix").unwrap(), "Fix spelling and grammar");
        assert_eq!(title("Fix this").unwrap(), "Fix spelling and grammar");
        assert_eq!(
            title("fix the grammar").unwrap(),
            "Fix spelling and grammar"
        );
        assert_eq!(title("proofread").unwrap(), "Fix spelling and grammar");
        assert_eq!(title("shorter").unwrap(), "Make it shorter");
        assert_eq!(title("shorten it").unwrap(), "Make it shorter");
        assert_eq!(title("formal").unwrap(), "Make it more formal");
        assert_eq!(title("friendlier").unwrap(), "Make it more casual");
        assert_eq!(title("improve").unwrap(), "Improve the writing");
    }

    #[test]
    fn translations_name_the_language() {
        assert_eq!(title("translate").unwrap(), "Translate into English");
        assert_eq!(
            title("translate to german").unwrap(),
            "Translate into German"
        );
        assert_eq!(
            title("translate into Macedonian").unwrap(),
            "Translate into Macedonian"
        );
        assert_eq!(title("tr de").unwrap(), "Translate into German");
        assert_eq!(
            title("translate it to french").unwrap(),
            "Translate into French"
        );
        // Not a language: not a rewrite (still a Google Translate search).
        assert_eq!(title("translate hello world"), None);
        assert_eq!(title("tr"), None);
    }

    #[test]
    fn free_requests() {
        assert_eq!(title("make it friendlier").unwrap(), "Make it friendlier");
        assert_eq!(
            title("make this a bullet list").unwrap(),
            "Make it a bullet list"
        );
        assert_eq!(title("rewrite as a tweet").unwrap(), "Rewrite as a tweet");
        // "make" alone, or "make coffee", is not about the selection.
        assert_eq!(title("make"), None);
        assert_eq!(title("make coffee"), None);
    }

    #[test]
    fn other_words_are_not_rewrites() {
        for query in [
            "firefox",
            "fi",
            "f",
            "fix my car",
            "shortcuts",
            "translator",
            "",
        ] {
            assert_eq!(title(query), None, "{query}");
        }
    }

    #[test]
    fn the_prompt_carries_the_instruction_and_the_text() {
        let rewrite = parse("fix").unwrap();
        let prompt = prompt(&rewrite, "  teh cat \n");
        assert!(prompt.starts_with("Fix the spelling"));
        assert!(prompt.contains("Reply with only the resulting text"));
        assert!(prompt.ends_with("\"\"\"\nteh cat\n\"\"\""));
    }

    #[test]
    fn answers_lose_wrappers_and_keep_the_original_spacing() {
        assert_eq!(clean("The cat.", "teh cat."), "The cat.");
        assert_eq!(clean("\"The cat.\"", "teh cat."), "The cat.");
        assert_eq!(clean("“The cat.”", "teh cat."), "The cat.");
        // Quotes the original had stay.
        assert_eq!(clean("\"The cat.\"", "\"teh cat.\""), "\"The cat.\"");
        assert_eq!(clean("```text\nThe cat.\n```", "teh cat."), "The cat.");
        assert_eq!(
            clean("```\nfn x() {}\n```", "```\nfn x(){}\n```"),
            "```\nfn x() {}\n```"
        );
        // A selected line keeps its line break; indentation stays.
        assert_eq!(clean("The cat.\n", "teh cat.\n"), "The cat.\n");
        assert_eq!(clean("The cat.", "  teh cat.\n"), "  The cat.\n");
    }

    #[test]
    fn previews_are_one_short_line() {
        assert_eq!(preview("a\n  b"), "“a b”");
        let long = "word ".repeat(30);
        let shown = preview(&long);
        assert!(shown.ends_with("…”"));
        assert!(shown.chars().count() <= 63);
    }
}
