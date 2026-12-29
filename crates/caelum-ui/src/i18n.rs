// SPDX-License-Identifier: AGPL-3.0-or-later
// Additional permission under AGPLv3 section 7: see LICENSE-EXCEPTION.md.

//! The languages of the interface. The texts are in `locales`, a Fluent file
//! for each language: see the README there. What a language has no text for
//! is in English.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use chrono::Locale as Calendar;
use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};

macro_rules! languages {
    ($($variant:ident $code:literal $name:literal $native:literal $calendar:ident;)*) => {
        /// A language the interface can be shown in.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Language {
            $($variant,)*
        }

        impl Language {
            /// All of them, in the order the settings list them.
            pub const ALL: &[Language] = &[$(Language::$variant,)*];

            /// Its tag, as `display.json` keeps it.
            pub fn code(self) -> &'static str {
                match self { $(Language::$variant => $code,)* }
            }

            /// What it is called in English.
            pub fn name(self) -> &'static str {
                match self { $(Language::$variant => $name,)* }
            }

            /// What it is called in itself.
            pub fn native_name(self) -> &'static str {
                match self { $(Language::$variant => $native,)* }
            }

            /// The names of its days and months.
            pub fn calendar(self) -> Calendar {
                match self { $(Language::$variant => Calendar::$calendar,)* }
            }

            fn texts(self) -> &'static str {
                match self {
                    $(Language::$variant => include_str!(concat!("../locales/", $code, ".ftl")),)*
                }
            }
        }
    };
}

languages! {
    En "en" "English" "English" en_US;
    Bg "bg" "Bulgarian" "Български" bg_BG;
    Bs "bs" "Bosnian" "Bosanski" bs_BA;
    Da "da" "Danish" "Dansk" da_DK;
    De "de" "German" "Deutsch" de_DE;
    Es "es" "Spanish" "Español" es_ES;
    Et "et" "Estonian" "Eesti" et_EE;
    Fi "fi" "Finnish" "Suomi" fi_FI;
    Fr "fr" "French" "Français" fr_FR;
    Hi "hi" "Hindi" "हिन्दी" hi_IN;
    Hr "hr" "Croatian" "Hrvatski" hr_HR;
    Ja "ja" "Japanese" "日本語" ja_JP;
    Ko "ko" "Korean" "한국어" ko_KR;
    Mk "mk" "Macedonian" "Македонски" mk_MK;
    Nl "nl" "Dutch" "Nederlands" nl_NL;
    Ru "ru" "Russian" "Русский" ru_RU;
    Sk "sk" "Slovak" "Slovenčina" sk_SK;
    Sr "sr" "Serbian" "Српски" sr_RS;
    Zh "zh" "Chinese" "中文" zh_CN;
}

impl Language {
    /// The language a tag names, or English where that is none of these.
    pub fn from_code(code: &str) -> Language {
        let known = Self::ALL.iter().find(|language| language.code() == code);
        known.copied().unwrap_or(Language::En)
    }
}

/// The texts of one language. They stay once read, so that a text without
/// variables is as cheap as one in the code.
struct Texts {
    bundle: FluentBundle<FluentResource>,
    plain: RefCell<HashMap<&'static str, Option<&'static str>>>,
}

thread_local! {
    /// The user's language. Everything is drawn on one thread.
    static CURRENT: Cell<Language> = const { Cell::new(Language::En) };
    static READ: RefCell<HashMap<Language, &'static Texts>> = RefCell::default();
}

pub(crate) fn set_language(language: Language) {
    CURRENT.set(language);
}

pub(crate) fn language() -> Language {
    CURRENT.get()
}

impl Texts {
    fn of(language: Language) -> &'static Texts {
        READ.with_borrow_mut(|read| {
            *read
                .entry(language)
                .or_insert_with(|| Box::leak(Box::new(Texts::read(language))))
        })
    }

    fn read(language: Language) -> Texts {
        // What is wrong in a file, the tests find; the rest of it still works.
        let resource = FluentResource::try_new(language.texts().to_owned())
            .unwrap_or_else(|(resource, _)| resource);
        let tag = language.code().parse().expect("a language tag");
        let mut bundle = FluentBundle::new(vec![tag]);
        // Marks around what is filled in, for text that runs both ways. No
        // language here is written from the right, and copied text would have
        // them too.
        bundle.set_use_isolating(false);
        let _ = bundle.add_resource(resource);
        Texts {
            bundle,
            plain: RefCell::default(),
        }
    }

    fn format(&self, key: &str, args: Option<&FluentArgs>) -> Option<String> {
        let pattern = self.bundle.get_message(key)?.value()?;
        let mut wrong = Vec::new();
        let text = self.bundle.format_pattern(pattern, args, &mut wrong);
        wrong.is_empty().then(|| text.into_owned())
    }

    fn plain(&self, key: &'static str) -> Option<&'static str> {
        *self
            .plain
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| Some(&*self.format(key, None)?.leak()))
    }
}

/// The text `key` in the user's language.
pub(crate) fn t(key: &'static str) -> &'static str {
    Texts::of(language())
        .plain(key)
        .or_else(|| Texts::of(Language::En).plain(key))
        .unwrap_or(key)
}

/// The same for one with variables; use [`tr!`](crate::i18n::tr).
pub(crate) fn fill(key: &'static str, args: &FluentArgs) -> String {
    Texts::of(language())
        .format(key, Some(args))
        .or_else(|| Texts::of(Language::En).format(key, Some(args)))
        .unwrap_or_else(|| key.to_owned())
}

/// The text of a key in the user's language with its variables filled in:
/// `tr!("typing-one", a = name)`.
macro_rules! tr {
    ($key:literal, $($name:ident = $value:expr),+ $(,)?) => {{
        let mut args = fluent_bundle::FluentArgs::new();
        $(args.set(stringify!($name), $value);)+
        $crate::i18n::fill($key, &args)
    }};
}
pub(crate) use tr;

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::path::Path;

    use super::*;

    /// The variables of each text in a file. Fails for a file that cannot be
    /// read, or has a text twice.
    fn texts(language: Language) -> BTreeMap<String, BTreeSet<String>> {
        let source = language.texts();
        if let Err((_, errors)) = FluentResource::try_new(source.to_owned()) {
            panic!("{}.ftl: {errors:?}", language.code());
        }
        let mut texts = BTreeMap::<String, BTreeSet<String>>::new();
        let mut last = String::new();
        for line in source.lines().filter(|line| !line.starts_with('#')) {
            if line.starts_with(|c: char| c.is_ascii_lowercase()) {
                last = line.split(' ').next().unwrap().to_owned();
                let twice = texts.insert(last.clone(), BTreeSet::new());
                assert!(twice.is_none(), "{}.ftl: {last} twice", language.code());
            }
            for after in line.split('$').skip(1) {
                let name = after.split(|c: char| !c.is_ascii_alphanumeric()).next();
                let variables = texts.get_mut(&last).unwrap();
                variables.insert(name.unwrap().to_owned());
            }
        }
        texts
    }

    /// The keys the code asks for, with the variables it gives them.
    fn asked(folder: &Path, asked: &mut BTreeMap<String, BTreeSet<String>>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                self::asked(&path, asked);
                continue;
            }
            if path.ends_with("i18n.rs") {
                continue;
            }
            let code = std::fs::read_to_string(&path).unwrap();
            for (call, variables) in [("t(", false), ("tr!(", true)] {
                for (at, _) in code.match_indices(call) {
                    let before = code[..at].chars().next_back();
                    if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '.') {
                        continue;
                    }
                    let Some(key) = code[at + call.len()..].trim_start().strip_prefix('"') else {
                        continue;
                    };
                    let (key, rest) = key.split_once('"').unwrap();
                    let mut names = BTreeSet::new();
                    if variables {
                        // Up to the parenthesis that ends the macro.
                        let mut depth = 0;
                        let end = rest.find(|c| {
                            depth += (c == '(') as i32 - (c == ')') as i32;
                            depth < 0
                        });
                        let mut depth = 0;
                        for argument in rest[..end.unwrap()].split(|c| {
                            depth += (c == '(') as i32 - (c == ')') as i32;
                            c == ',' && depth == 0
                        }) {
                            if let Some((name, _)) = argument.split_once(" = ") {
                                names.insert(name.trim().to_owned());
                            }
                        }
                    }
                    let known = asked.insert(key.to_owned(), names.clone());
                    assert!(known.is_none_or(|known| known == names), "{key}");
                }
            }
        }
    }

    #[test]
    fn the_code_and_the_english_texts_agree() {
        let mut used = BTreeMap::new();
        asked(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut used,
        );
        let english = texts(Language::En);
        for (key, variables) in &used {
            assert_eq!(english.get(key), Some(variables), "{key}");
        }
        let unused: Vec<_> = english.keys().filter(|k| !used.contains_key(*k)).collect();
        assert!(unused.is_empty(), "no longer used: {unused:?}");
    }

    /// A file may leave texts out, but has none that English does not, and
    /// none with other variables.
    #[test]
    fn translations_fit_the_english_texts() {
        let english = texts(Language::En);
        for &language in Language::ALL {
            for (key, variables) in texts(language) {
                let place = format!("{key} in {}.ftl", language.code());
                assert_eq!(english.get(&key), Some(&variables), "{place}");
            }
        }
    }

    #[test]
    fn every_text_can_be_shown_for_any_number() {
        for &language in Language::ALL {
            set_language(language);
            for (key, variables) in texts(language) {
                for count in [0, 1, 2, 3, 5, 11, 21, 100] {
                    let mut args = FluentArgs::new();
                    for name in &variables {
                        match name.as_str() {
                            "count" | "megabytes" => args.set(name.clone(), count),
                            _ => args.set(name.clone(), "Ann"),
                        }
                    }
                    let text = Texts::of(language).format(&key, Some(&args));
                    let text = text.unwrap_or_else(|| panic!("{key} in {}", language.code()));
                    assert!(!text.contains('{') && !text.is_empty(), "{text}");
                }
            }
        }
    }

    #[test]
    fn numbers_and_names_take_the_forms_of_the_language() {
        let replies = |count: u64| tr!("replies", count = count);
        assert_eq!(
            (replies(1), replies(2)),
            ("1 reply".into(), "2 replies".into())
        );
        set_language(Language::Ru);
        let forms = [1, 2, 5, 21].map(replies);
        assert_eq!(forms, ["1 ответ", "2 ответа", "5 ответов", "21 ответ"]);
        set_language(Language::De);
        assert_eq!(t("cancel"), "Abbrechen");
        assert_eq!(tr!("typing-one", a = "Ann"), "Ann schreibt …");
    }

    #[test]
    fn a_language_is_known_by_its_tag() {
        for &language in Language::ALL {
            assert_eq!(Language::from_code(language.code()), language);
        }
        assert_eq!(Language::from_code("tlh"), Language::En);
    }
}
