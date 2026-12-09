# ADR 0009: Unicode character properties (ICU4X `icu_properties`)

Status: accepted.

## Context
Several engine features need Unicode character data that changes with each Unicode release:
- CSS `::first-letter` includes the punctuation around the first letter, defined by General_Category: Ps, Pe, Pi, Pf, Po. 339 WPT css/CSS2 `first-letter-punctuation-*` reftests each cover one such code point.
- JS RegExp `\p{...}`/`\P{...}` and the `v` flag (about 1500 Test262 tests) need General_Category, Script, Script_Extensions and binary properties.
- Later: line breaking (UAX #14), bidi classes and word boundaries.

Hand-written tables would be large, error-prone and stale after each Unicode release.

## Decision
Add the wrapper crate `aeris-unicode`. It uses `icu_properties =2.1.2` (ICU4X, Unicode Consortium) with `compiled_data`, so the data is baked into the binary, with no runtime data loading or file access. Engine crates depend only on `aeris-unicode`, never on ICU4X directly, so the backing library can be replaced.

New crates: icu_properties, icu_properties_data, icu_collections, icu_provider, icu_locale_core, zerovec(-derive), zerofrom(-derive), zerotrie, yoke(-derive), litemap, potential_utf, tinystr, writeable. These are Unicode-3.0 licensed, a permissive OSI-approved license. Also added: displaydoc and stable_deref_trait (MIT OR Apache-2.0) and synstructure (MIT; build-time proc-macro helper). All of them are available in the offline registry cache.

ICU4X is a data and lookup library. It is not a browser engine or a JS VM, so ADR 0001 (engine independence) is unaffected.

## Alternatives
- Generate our own tables from UCD files (UnicodeData.txt, Scripts.txt). This means more code and generator upkeep, and the UCD files are not vendored.
- `unicode-properties` 0.1 (in cache): it covers General_Category but not Script_Extensions or the full binary property set RegExp needs.
- `finl_unicode`: covers only a subset of categories.

## Falsification
- `aeris-unicode` unit tests check known categories (Lu, Ps, Po from the fullwidth range, Pd and Pc excluded from first-letter punctuation).
- WPT `first-letter-punctuation-*` reftest results.
- Test262 `built-ins/RegExp/property-escapes` once RegExp uses it.
