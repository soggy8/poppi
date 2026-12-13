use crate::config::SearchConfig;
use crate::utils;
use gtk::gio;
use std::process::Command;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Google,
    DuckDuckGo,
    Youtube,
    Chatgpt,
    Wikipedia,
    Translate,
}

/// Languages `tr … to <language>` understands, with their codes.
const LANGUAGES: &[(&str, &str)] = &[
    ("english", "en"),
    ("macedonian", "mk"),
    ("serbian", "sr"),
    ("croatian", "hr"),
    ("bosnian", "bs"),
    ("slovenian", "sl"),
    ("bulgarian", "bg"),
    ("albanian", "sq"),
    ("greek", "el"),
    ("turkish", "tr"),
    ("german", "de"),
    ("french", "fr"),
    ("spanish", "es"),
    ("italian", "it"),
    ("portuguese", "pt"),
    ("dutch", "nl"),
    ("polish", "pl"),
    ("czech", "cs"),
    ("russian", "ru"),
    ("ukrainian", "uk"),
    ("swedish", "sv"),
    ("norwegian", "no"),
    ("danish", "da"),
    ("finnish", "fi"),
    ("hungarian", "hu"),
    ("romanian", "ro"),
    ("chinese", "zh-CN"),
    ("japanese", "ja"),
    ("korean", "ko"),
    ("arabic", "ar"),
    ("hindi", "hi"),
];

/// `good morning to german` -> ("good morning", "de"); English by default.
pub fn translation_target(text: &str) -> (&str, &'static str) {
    let lower = text.to_lowercase();
    for separator in [" to ", " in ", " into "] {
        if let Some(position) = lower.rfind(separator) {
            let language = lower[position + separator.len()..].trim();
            let code = LANGUAGES
                .iter()
                .find(|(name, code)| *name == language || code.eq_ignore_ascii_case(language))
                .map(|(_, code)| *code);
            if let Some(code) = code {
                let rest = text[..position].trim();
                if !rest.is_empty() {
                    return (rest, code);
                }
            }
        }
    }
    (text.trim(), "en")
}

/// A language's lowercase name from its name or code ("de" → "german").
pub fn language_by_name_or_code(text: &str) -> Option<String> {
    let text = text.trim().to_lowercase();
    LANGUAGES
        .iter()
        .find(|(name, code)| *name == text || code.eq_ignore_ascii_case(&text))
        .map(|(name, _)| name.to_string())
}

pub fn language_name(code: &str) -> String {
    LANGUAGES
        .iter()
        .find(|(_, c)| *c == code)
        .map(|(name, _)| {
            let mut chars = name.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        })
        .unwrap_or_else(|| code.to_string())
}

impl Engine {
    /// The engines that can be the default search; translation only
    /// runs with its `tr` prefix.
    pub const ALL: [Engine; 5] = [
        Engine::Google,
        Engine::DuckDuckGo,
        Engine::Youtube,
        Engine::Chatgpt,
        Engine::Wikipedia,
    ];

    /// The name used in the config file.
    pub fn id(self) -> &'static str {
        match self {
            Engine::Google => "google",
            Engine::DuckDuckGo => "duckduckgo",
            Engine::Youtube => "youtube",
            Engine::Chatgpt => "chatgpt",
            Engine::Wikipedia => "wikipedia",
            Engine::Translate => "translate",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Engine::Google => "Google",
            Engine::DuckDuckGo => "DuckDuckGo",
            Engine::Youtube => "YouTube",
            Engine::Chatgpt => "ChatGPT",
            Engine::Wikipedia => "Wikipedia",
            Engine::Translate => "Google Translate",
        }
    }

    pub fn from_id(id: &str) -> Option<Engine> {
        let id = id.trim().to_lowercase();
        Engine::ALL.into_iter().find(|e| e.id() == id)
    }

    pub fn is_enabled(self, config: &SearchConfig) -> bool {
        match self {
            Engine::Youtube => config.youtube_enabled,
            Engine::Chatgpt => config.chatgpt_enabled,
            Engine::Google | Engine::DuckDuckGo | Engine::Wikipedia | Engine::Translate => true,
        }
    }

    pub fn url(self, query: &str) -> String {
        if self == Engine::Translate {
            let (text, target) = translation_target(query);
            return format!(
                "https://translate.google.com/?sl=auto&tl={}&text={}&op=translate",
                target,
                urlencoding::encode(text)
            );
        }
        let q = urlencoding::encode(query);
        match self {
            Engine::Google => format!("https://www.google.com/search?q={}", q),
            Engine::DuckDuckGo => format!("https://duckduckgo.com/?q={}", q),
            Engine::Youtube => format!("https://www.youtube.com/results?search_query={}", q),
            Engine::Chatgpt => format!("https://chatgpt.com/?q={}", q),
            // Special:Search goes straight to the article when one matches.
            // Handled above, with the target language.
            Engine::Translate => format!(
                "https://translate.google.com/?sl=auto&tl=en&text={}&op=translate",
                q
            ),
            Engine::Wikipedia => format!(
                "https://en.wikipedia.org/wiki/Special:Search?search={}&go=Go",
                q
            ),
        }
    }
}

/// Engines offered when a query matches nothing else: the configured default
/// first, then the other enabled ones. DuckDuckGo only appears as the default.
pub fn fallback_engines(config: &SearchConfig) -> Vec<Engine> {
    let default = Engine::from_id(&config.default_engine)
        .filter(|e| e.is_enabled(config))
        .unwrap_or(Engine::Google);
    let mut engines = vec![default];
    for engine in [Engine::Google, Engine::Youtube, Engine::Chatgpt] {
        if engine.is_enabled(config) && !engines.contains(&engine) {
            engines.push(engine);
        }
    }
    engines
}

pub fn open(
    engine: Engine,
    query: &str,
    context: Option<&gio::AppLaunchContext>,
) -> Result<(), String> {
    open_url(&engine.url(query), context)
}

pub fn open_url(url: &str, context: Option<&gio::AppLaunchContext>) -> Result<(), String> {
    if gio::AppInfo::launch_default_for_uri(url, context).is_ok() {
        return Ok(());
    }
    if utils::has_command("xdg-open") {
        return utils::spawn_detached(Command::new("xdg-open").arg(url));
    }
    Err("Could not open a browser".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translations_take_a_target_language() {
        assert_eq!(translation_target("good morning"), ("good morning", "en"));
        assert_eq!(
            translation_target("good morning to German"),
            ("good morning", "de")
        );
        assert_eq!(translation_target("добро утро in en"), ("добро утро", "en"));
        assert_eq!(translation_target("go to school"), ("go to school", "en"));
        assert_eq!(translation_target("thanks to mk"), ("thanks", "mk"));
        assert_eq!(language_name("mk"), "Macedonian");
        assert!(Engine::Translate
            .url("thanks to mk")
            .ends_with("tl=mk&text=thanks&op=translate"));
    }

    #[test]
    fn urls_carry_the_encoded_query() {
        assert_eq!(
            Engine::Google.url("rust gtk"),
            "https://www.google.com/search?q=rust%20gtk"
        );
        assert_eq!(
            Engine::Youtube.url("a&b"),
            "https://www.youtube.com/results?search_query=a%26b"
        );
        assert_eq!(Engine::Chatgpt.url("hello"), "https://chatgpt.com/?q=hello");
    }

    #[test]
    fn fallback_order_follows_config() {
        let mut config = SearchConfig::default();
        assert_eq!(
            fallback_engines(&config),
            vec![Engine::Google, Engine::Youtube, Engine::Chatgpt]
        );

        config.default_engine = "youtube".to_string();
        assert_eq!(fallback_engines(&config)[0], Engine::Youtube);

        config.youtube_enabled = false;
        config.chatgpt_enabled = false;
        assert_eq!(fallback_engines(&config), vec![Engine::Google]);

        config.default_engine = "duckduckgo".to_string();
        assert_eq!(
            fallback_engines(&config),
            vec![Engine::DuckDuckGo, Engine::Google]
        );

        config.default_engine = "nonsense".to_string();
        assert_eq!(fallback_engines(&config), vec![Engine::Google]);
    }
}
