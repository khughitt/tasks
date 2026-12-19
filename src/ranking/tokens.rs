// The frozen tokenizer emits words first, then overlapping evidence from
// flags and identifiers. Dots alone do not make a filename a compound.
pub(super) fn tokens(lower: &str) -> impl Iterator<Item = &str> {
    let words = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| s.len() >= 2 && !stop(s));
    let compounds = lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || "._-/:".contains(c)))
        .flat_map(compounds);
    words.chain(compounds)
}

fn stop(word: &str) -> bool {
    matches!(
        word,
        "the"
            | "and"
            | "for"
            | "with"
            | "that"
            | "this"
            | "from"
            | "was"
            | "were"
            | "are"
            | "not"
            | "but"
            | "its"
            | "into"
            | "when"
            | "then"
            | "than"
            | "only"
            | "one"
            | "has"
            | "had"
            | "have"
            | "via"
            | "use"
            | "used"
            | "using"
            | "which"
            | "what"
            | "does"
            | "did"
            | "can"
            | "could"
            | "should"
            | "would"
            | "after"
            | "before"
            | "over"
            | "under"
            | "about"
            | "also"
            | "each"
            | "every"
            | "more"
            | "most"
            | "other"
            | "same"
            | "such"
            | "been"
            | "being"
            | "there"
            | "their"
            | "they"
            | "them"
            | "these"
            | "those"
            | "will"
            | "just"
            | "still"
            | "here"
            | "where"
            | "while"
            | "some"
            | "any"
            | "all"
            | "out"
            | "off"
            | "per"
            | "in"
            | "on"
            | "of"
            | "to"
            | "is"
            | "it"
            | "as"
            | "at"
            | "by"
            | "or"
            | "an"
            | "be"
            | "do"
            | "no"
            | "so"
            | "up"
            | "if"
            | "we"
            | "he"
            | "my"
            | "us"
            | "me"
            | "am"
    )
}

// The flag alternative has precedence, even inside a longer path.
// The other alternative consumes maximal segments separated by / or :.
// A single segment needs an interior - or _ with text on both sides.
fn compounds(mut rest: &str) -> impl Iterator<Item = &str> {
    std::iter::from_fn(move || {
        while !rest.is_empty() {
            rest = rest.trim_start_matches(['/', ':']);
            if rest.is_empty() {
                break;
            }
            let flag = rest
                .strip_prefix('-')
                .map(|s| s.strip_prefix('-').unwrap_or(s))
                .is_some_and(|s| s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric));
            let len = if flag {
                rest.find(['.', '/', ':']).unwrap_or(rest.len())
            } else {
                let mut segments = rest.split(['/', ':']);
                let first = segments.next().unwrap();
                let mut len = first.len();
                for next in segments.take_while(|s| !s.is_empty()) {
                    len += 1 + next.len();
                }
                if len == first.len() && (len < 3 || !first[1..len - 1].contains(['-', '_'])) {
                    rest = &rest[len..];
                    continue;
                }
                len
            };
            let token = rest[..len].trim_matches('.');
            rest = &rest[len..];
            if token.len() >= 2 && token.contains(['-', '_', '/', ':', '.']) {
                return Some(token);
            }
        }
        None
    })
}

#[test]
fn words_before_non_overlapping_compounds() {
    let input = "the of -f --all-projects src/file.rs a_b tt.toml .tt.toml from:mind6 12.34.a. a:b:c foo- foo--bar. xy xy";
    assert_eq!(
        tokens(input).collect::<Vec<_>>(),
        [
            "projects",
            "src",
            "file",
            "rs",
            "tt",
            "toml",
            "tt",
            "toml",
            "mind6",
            "12",
            "34",
            "foo",
            "foo",
            "bar",
            "xy",
            "xy",
            "-f",
            "--all-projects",
            "src/file.rs",
            "a_b",
            "from:mind6",
            "a:b:c",
            "foo--bar"
        ]
    );
}
