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
}
