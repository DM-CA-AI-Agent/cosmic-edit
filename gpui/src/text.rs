// SPDX-License-Identifier: GPL-3.0-only

//! The editor's translations, shared with the libcosmic app.

use std::sync::LazyLock;

use gpui::SharedString;
use i18n_embed::{DefaultLocalizer, LanguageLoader, Localizer, fluent::FluentLanguageLoader};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "../i18n/"]
struct Localizations;

static LOADER: LazyLock<FluentLanguageLoader> = LazyLock::new(|| {
    let language = "en".parse().expect("en is a language tag");
    let loader = FluentLanguageLoader::new("cosmic_edit", language);
    if let Err(error) = loader.load_fallback_language(&Localizations) {
        log::error!("cannot load the English strings: {error}");
    }
    loader
});

pub fn localize() {
    let requested = i18n_embed::DesktopLanguageRequester::requested_languages();
    let localizer = DefaultLocalizer::new(&*LOADER, &Localizations);
    if let Err(error) = localizer.select(&requested) {
        log::warn!("cannot load the translations: {error}");
    }
}

/// "Tab width: 4", in the user's language.
pub fn tab_width_label(width: u16) -> SharedString {
    let args = std::collections::HashMap::from([("tab_width", width)]);
    // Without the invisible marks that Fluent puts around what it fills in.
    LOADER
        .get_args("tab-width", args)
        .replace(['\u{2068}', '\u{2069}'], "")
        .into()
}

/// The translation of `id`, or `id` itself so a missing string is visible.
pub fn text(id: &str) -> SharedString {
    if LOADER.has(id) {
        LOADER.get(id).into()
    } else {
        id.to_owned().into()
    }
}

/// A menu label without the dots that say a dialog follows.
pub fn label(id: &str) -> SharedString {
    text(id)
        .trim_end_matches(['.', '\u{2026}'])
        .to_owned()
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_label_has_a_translation() {
        // Every literal handed to the functions above, so a new one cannot be missed.
        let ids = ["text(\"", "label(\""]
            .iter()
            .flat_map(|call| include_str!("window.rs").split(call).skip(1))
            .filter_map(|rest| rest.split('"').next());
        let mut checked = 0;
        for id in ids {
            assert!(LOADER.has(id), "{id}");
            checked += 1;
        }
        assert!(checked > 20, "found only {checked}");
    }
}
