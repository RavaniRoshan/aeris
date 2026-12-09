//! Unicode character properties (ADR 0009), backed by ICU4X compiled data
//! (`icu_properties`, Unicode-3.0 license). All lookups are infallible and allocation-free.
pub use icu_properties::props::GeneralCategory;
use icu_properties::props::GeneralCategoryGroup;
use icu_properties::CodePointMapData;

/// The Unicode General_Category of `c`.
pub fn general_category(c: char) -> GeneralCategory {
    CodePointMapData::<GeneralCategory>::new().get(c)
}

/// True for General_Category P* (all punctuation).
pub fn is_punctuation(c: char) -> bool {
    GeneralCategoryGroup::Punctuation.contains(general_category(c))
}

/// Punctuation that `::first-letter` includes around the first letter (CSS Pseudo-Elements 4
/// section 2.1: Ps, Pe, Pi, Pf, Po; dash and connector punctuation are excluded).
pub fn is_first_letter_punctuation(c: char) -> bool {
    use GeneralCategory as G;
    matches!(
        general_category(c),
        G::OpenPunctuation
            | G::ClosePunctuation
            | G::InitialPunctuation
            | G::FinalPunctuation
            | G::OtherPunctuation
    )
}

/// True for General_Category Zs (space separators).
pub fn is_space_separator(c: char) -> bool {
    general_category(c) == GeneralCategory::SpaceSeparator
}

/// Code point ranges (inclusive, sorted) of an ECMA-262 Unicode property expression
/// (`\p{name}` or `\p{name=value}`, ECMA-262 22.2.2.9), with strict, case-sensitive
/// name matching. None if the name or value is not valid ECMA-262 syntax. Properties of
/// strings (`v` flag only) are not handled here; see [`is_property_of_strings`].
pub fn ecma262_property(name: &str, value: Option<&str>) -> Option<Vec<(u32, u32)>> {
    use icu_properties::props::Script;
    use icu_properties::script::ScriptWithExtensions;
    use icu_properties::{CodePointSetData, PropertyParser};
    let ranges = |it: &mut dyn Iterator<Item = std::ops::RangeInclusive<u32>>| -> Vec<(u32, u32)> {
        it.map(|r| (*r.start(), *r.end())).collect()
    };
    let gc = |v: &str| -> Option<Vec<(u32, u32)>> {
        let g = PropertyParser::<GeneralCategoryGroup>::new().get_strict(v)?;
        Some(ranges(
            &mut CodePointMapData::<GeneralCategory>::new().iter_ranges_for_group(g),
        ))
    };
    match value {
        Some(v) => match name {
            "General_Category" | "gc" => gc(v),
            "Script" | "sc" => {
                let sc = PropertyParser::<Script>::new().get_strict(v)?;
                Some(ranges(
                    &mut CodePointMapData::<Script>::new().iter_ranges_for_value(sc),
                ))
            }
            "Script_Extensions" | "scx" => {
                let sc = PropertyParser::<Script>::new().get_strict(v)?;
                Some(ranges(
                    &mut ScriptWithExtensions::new().get_script_extensions_ranges(sc),
                ))
            }
            _ => None,
        },
        None => match name {
            "Any" => Some(vec![(0, 0x10ffff)]),
            "ASCII" => Some(vec![(0, 0x7f)]),
            "Assigned" => Some(ranges(
                &mut CodePointMapData::<GeneralCategory>::new()
                    .iter_ranges_for_value_complemented(GeneralCategory::Unassigned),
            )),
            // ECMA-262 table 67 also lists `space` (PropertyAliases.txt) for White_Space.
            "space" => ecma262_property("White_Space", None),
            _ => match CodePointSetData::new_for_ecma262(name.as_bytes()) {
                Some(set) => Some(ranges(&mut set.iter_ranges())),
                None => gc(name),
            },
        },
    }
}

/// ECMA-262 binary Unicode properties of strings (valid only with the `v` flag).
pub fn is_property_of_strings(name: &str) -> bool {
    matches!(
        name,
        "Basic_Emoji"
            | "Emoji_Keycap_Sequence"
            | "RGI_Emoji_Modifier_Sequence"
            | "RGI_Emoji_Flag_Sequence"
            | "RGI_Emoji_Tag_Sequence"
            | "RGI_Emoji_ZWJ_Sequence"
            | "RGI_Emoji"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn categories() {
        assert_eq!(general_category('A'), GeneralCategory::UppercaseLetter);
        assert_eq!(general_category('('), GeneralCategory::OpenPunctuation);
        assert_eq!(
            general_category('\u{FF65}'),
            GeneralCategory::OtherPunctuation
        );
        assert!(is_first_letter_punctuation('\u{00AB}')); // « Pi
        assert!(is_first_letter_punctuation('"'));
        assert!(!is_first_letter_punctuation('-')); // Pd
        assert!(!is_first_letter_punctuation('_')); // Pc
        assert!(is_punctuation('-'));
        assert!(!is_punctuation('T'));
        assert!(is_space_separator('\u{3000}'));
    }

    #[test]
    fn ecma262_properties() {
        let has = |r: &[(u32, u32)], c: u32| r.iter().any(|&(a, b)| a <= c && c <= b);
        let lu = ecma262_property("Lu", None).unwrap();
        assert!(has(&lu, 'A' as u32) && !has(&lu, 'a' as u32));
        let l = ecma262_property("General_Category", Some("Letter")).unwrap();
        assert!(has(&l, 'a' as u32) && has(&l, 0x4e00));
        let greek = ecma262_property("Script", Some("Greek")).unwrap();
        assert!(has(&greek, 0x3b1) && !has(&greek, 'a' as u32));
        let scx = ecma262_property("scx", Some("Grek")).unwrap();
        assert!(has(&scx, 0x342)); // COMBINING GREEK PERISPOMENI (Inherited, scx Grek)
        assert!(has(
            &ecma262_property("Alphabetic", None).unwrap(),
            'x' as u32
        ));
        assert!(has(&ecma262_property("Any", None).unwrap(), 0x10ffff));
        assert!(has(&ecma262_property("space", None).unwrap(), 0x3000));
        assert!(!has(&ecma262_property("Assigned", None).unwrap(), 0x378));
        // Strict matching: case-sensitive, no loose forms, no unknown names.
        assert!(ecma262_property("lu", None).is_none());
        assert!(ecma262_property("General_Category", Some("lu")).is_none());
        assert!(ecma262_property("Script", None).is_none());
        assert!(ecma262_property("Block", Some("Basic_Latin")).is_none());
        assert!(ecma262_property("ascii", None).is_none());
    }
}
