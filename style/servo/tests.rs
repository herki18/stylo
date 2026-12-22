/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for features that Servo exposes behind prefs.

use crate::context::QuirksMode;
use crate::device::Device;
use crate::device::servo::{FontMetricsProvider, MediaData};
use crate::font_metrics::FontMetrics;
use crate::media_queries::{MediaList, MediaType};
use crate::properties::style_structs::Font;
use crate::properties::{
    ComputedValues, PropertyDeclarationBlock, PropertyId, parse_style_attribute,
};
use crate::queries::values::{
    PrefersColorScheme, PrefersContrast, PrefersReducedMotion, PrefersReducedTransparency,
};
use crate::servo::media_features::PointerCapabilities;
use crate::shared_lock::{SharedRwLock, StylesheetGuards, ToCssWithGuard};
use crate::stylesheets::{
    AllowImportRules, CssRule, CssRuleType, DocumentStyleSheet, Origin, Stylesheet, UrlExtraData,
};
use crate::stylist::Stylist;
use crate::values::computed::font::GenericFontFamily;
use crate::values::computed::{Context, Length};
use crate::values::specified::font::QueryFontMetricsFlags;
use euclid::{Scale, Size2D};
use servo_arc::Arc;
use static_prefs::set_pref;
use style_traits::CssString;
use url::Url;

/// Every glyph of this font is as wide as the font size, like in Ahem.
#[derive(Debug)]
struct TestFontMetricsProvider;

impl FontMetricsProvider for TestFontMetricsProvider {
    fn query_font_metrics(
        &self,
        _vertical: bool,
        _font: &Font,
        base_size: Length,
        _flags: QueryFontMetricsFlags,
    ) -> FontMetrics {
        FontMetrics {
            x_height: Some(base_size * 0.5),
            zero_advance_measure: Some(base_size),
            ascent: base_size,
            ..Default::default()
        }
    }

    fn base_size_for_generic(&self, _generic: GenericFontFamily) -> Length {
        Length::new(16.)
    }
}

/// A 800x600 screen.
fn device() -> Device {
    Device::new(
        ComputedValues::initial_values_with_font_override(Font::initial_values()),
        Box::new(TestFontMetricsProvider),
        "Submit".into(),
        (0, 0),
        MediaData {
            media_type: MediaType::screen(),
            viewport_size: Size2D::new(800., 600.),
            device_size: Size2D::new(800., 600.),
            device_pixel_ratio: Scale::new(1.),
            quirks_mode: QuirksMode::NoQuirks,
            prefers_color_scheme: PrefersColorScheme::Light,
            prefers_contrast: PrefersContrast::NoPreference,
            prefers_reduced_motion: PrefersReducedMotion::NoPreference,
            prefers_reduced_transparency: PrefersReducedTransparency::NoPreference,
            primary_pointer_capabilities: PointerCapabilities::default(),
            all_pointer_capabilities: PointerCapabilities::default(),
        },
    )
}

fn url_data() -> UrlExtraData {
    Url::parse("about:blank").unwrap().into()
}

fn parse_declarations(css: &str) -> PropertyDeclarationBlock {
    parse_style_attribute(
        css,
        &url_data(),
        None,
        QuirksMode::NoQuirks,
        CssRuleType::Style,
    )
}

/// Serializes the value of `property` after parsing `property: value`, or returns an empty string
/// if it doesn't parse.
fn specified(property: &str, value: &str) -> String {
    let block = parse_declarations(&format!("{property}: {value}"));
    serialize(&block, property)
}

fn serialize(block: &PropertyDeclarationBlock, property: &str) -> String {
    let id = PropertyId::parse_enabled_for_all_content(property)
        .unwrap_or_else(|_| panic!("{property} isn't enabled"));
    let mut result = CssString::new();
    block.property_value_to_css(&id, &mut result).unwrap();
    result.to_string()
}

fn stylesheet(css: &str, origin: Origin, lock: &SharedRwLock) -> Stylesheet {
    Stylesheet::from_str(
        css,
        url_data(),
        origin,
        Arc::new(lock.wrap(MediaList::empty())),
        lock.clone(),
        None,
        None,
        QuirksMode::NoQuirks,
        AllowImportRules::Yes,
    )
}

/// Serializes the rules of an author style sheet.
fn rules(css: &str) -> Vec<String> {
    let lock = SharedRwLock::new();
    let sheet = stylesheet(css, Origin::Author, &lock);
    let guard = lock.read();
    let contents = sheet.contents.read_with(&guard);
    contents
        .rules(&guard)
        .iter()
        .map(|rule| rule.to_css_string(&guard).to_string())
        .collect()
}

fn stylist(css: &str) -> Stylist {
    let lock = SharedRwLock::new();
    let sheet = stylesheet(css, Origin::Author, &lock);
    let mut stylist = Stylist::new(device(), QuirksMode::NoQuirks);
    let guard = lock.read();
    stylist.append_stylesheet(DocumentStyleSheet(Arc::new(sheet)), &guard);
    stylist.flush(&StylesheetGuards::same(&guard));
    stylist
}

#[test]
fn container_rule() {
    set_pref!("layout.css.container-queries.enabled", true);
    let css = "@container (width > 10cqw) { div { width: 1px; } }";
    assert_eq!(rules(css).len(), 1);
    assert!(rules(css)[0].starts_with("@container (width > 10cqw) {"));
    assert!(stylist(css).has_container_conditions());
    assert!(!stylist("div { width: 1px }").has_container_conditions());
}

#[test]
fn container_units() {
    use crate::values::computed::ToComputedValue;
    use crate::values::specified::Length as SpecifiedLength;
    use crate::values::specified::length::NoCalcLength;

    set_pref!("layout.css.container-queries.enabled", true);
    for unit in ["cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax"] {
        let value = format!("calc(1px + 10{unit})");
        assert_eq!(specified("width", &value), format!("calc(10{unit} + 1px)"));
    }

    // Without a container they're relative to the small viewport.
    let device = device();
    Context::for_media_query_evaluation(&device, QuirksMode::NoQuirks, |context| {
        for (unit, expected) in [("cqw", 80.), ("cqh", 60.), ("cqmin", 60.), ("cqmax", 80.)] {
            let length = SpecifiedLength::new(
                NoCalcLength::parse_dimension_with_flags(
                    style_traits::ParsingMode::DEFAULT,
                    /* in_page_rule = */ false,
                    10.,
                    unit,
                )
                .unwrap(),
            );
            assert_eq!(length.to_computed_value(context).px(), expected, "{unit}");
        }
    });
}

#[test]
fn page_rule() {
    set_pref!("layout.css.page-rule.enabled", true);
    assert_eq!(
        rules("@page { margin-top: 10px; }"),
        ["@page { margin-top: 10px; }"]
    );
    assert_eq!(rules("@page toc:first { color: red }").len(), 1);
}

#[test]
fn counter_style_rule() {
    set_pref!("layout.css.counter-style-at-rule.enabled", true);
    let rules = rules("@counter-style foo { system: cyclic; symbols: ‣; suffix: \" \"; }");
    assert_eq!(rules.len(), 1);
    assert!(rules[0].starts_with("@counter-style foo { "));
    assert!(rules[0].contains("system: cyclic;"));
    assert!(rules[0].contains("symbols:"));
    assert!(rules[0].contains("suffix:"));
    assert!(!rules[0].contains('\n'));
}

#[test]
fn font_feature_values_rule() {
    let lock = SharedRwLock::new();
    let sheet = stylesheet(
        "@font-feature-values test_family {
            @annotation { note: 6; }
            @ornaments { ornament: 7; }
            @stylistic { style: 8; }
            @swash { flourish: 9; }
            @character-variant { variant: 10 11; }
            @styleset { set: 12 13 14; }
            @historical-forms { history: 15; }
        }",
        Origin::Author,
        &lock,
    );
    let guard = lock.read();
    let contents = sheet.contents.read_with(&guard);
    let [CssRule::FontFeatureValues(rule)] = contents.rules(&guard) else {
        panic!("Expected one @font-feature-values rule");
    };
    assert_eq!(rule.annotation[0].value.0, 6);
    assert_eq!(rule.ornaments[0].value.0, 7);
    assert_eq!(rule.stylistic[0].value.0, 8);
    assert_eq!(rule.swash[0].value.0, 9);
    let variant = &rule.character_variant[0].value;
    assert_eq!((variant.0, variant.1), (10, Some(11)));
    assert_eq!(rule.styleset[0].value.0, vec![12, 13, 14]);
    assert_eq!(rule.historical_forms[0].value.0, 15);

    let serialized = rule.to_css_string(&guard).to_string();
    assert!(serialized.starts_with("@font-feature-values test_family"));
    for block in [
        "@annotation",
        "@ornaments",
        "@stylistic",
        "@swash",
        "@character-variant",
        "@styleset",
        "@historical-forms",
    ] {
        assert!(serialized.contains(block), "missing {block}: {serialized}");
    }
}

#[test]
fn counters() {
    set_pref!("layout.css.counters.enabled", true);
    for (value, expected) in [
        ("none", "none"),
        ("a", "a 0"),
        ("a 5 b -5", "a 5 b -5"),
        ("a /* comment */ +7", "a 7"),
        ("reversed(a)", "reversed(a)"),
        ("reversed(a) 3", "reversed(a) 3"),
        ("a 2147483648 b -2147483649", "a 2147483648 b -2147483649"),
        (
            "a 99999999999999999999 b -99999999999999999999",
            "a 9223372036854775807 b -9223372036854775807",
        ),
        ("a calc(1 + 2)", "a calc(3)"),
        ("a 1.5", ""),
        ("5", ""),
    ] {
        assert_eq!(specified("counter-reset", value), expected, "{value}");
    }
    assert_eq!(specified("counter-increment", "a b 2"), "a 1 b 2");
    assert_eq!(specified("counter-increment", "reversed(a)"), "");
    assert_eq!(specified("counter-set", "a 1"), "a 1");
}
