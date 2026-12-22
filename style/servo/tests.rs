/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Tests for features that Servo exposes behind prefs.

use crate::context::QuirksMode;
use crate::device::Device;
use crate::device::servo::{FontMetricsProvider, MediaData};
use crate::font_metrics::{FONT_ASPECT_QUERY_SIZE, FontMetrics};
use crate::media_queries::{MediaList, MediaType};
use crate::parser::{Parse, ParserContext};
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
    AllowImportRules, CssRule, CssRuleType, CustomMediaEvaluator, DocumentStyleSheet, Origin,
    Stylesheet, UrlExtraData,
};
use crate::stylist::Stylist;
use crate::values::computed::font::GenericFontFamily;
use crate::values::computed::{Context, Length};
use crate::values::specified::font::QueryFontMetricsFlags;
use cssparser::Parser;
use euclid::{Scale, Size2D};
use servo_arc::Arc;
use static_prefs::set_pref;
use style_traits::{CssString, ParsingMode};
use url::Url;

/// Every glyph of this font is as wide as the font size, like in Ahem.
#[derive(Debug)]
struct TestFontMetricsProvider;

impl FontMetricsProvider for TestFontMetricsProvider {
    fn query_font_metrics(
        &self,
        _vertical: bool,
        _font: &Font,
        mut base_size: Length,
        flags: QueryFontMetricsFlags,
    ) -> FontMetrics {
        if flags.contains(QueryFontMetricsFlags::UNADJUSTED_ASPECT) {
            base_size = Length::new(FONT_ASPECT_QUERY_SIZE);
        }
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

fn parser_context(url_data: &UrlExtraData) -> ParserContext<'_> {
    ParserContext::new(
        Origin::Author,
        url_data,
        Some(CssRuleType::Style),
        ParsingMode::DEFAULT,
        QuirksMode::NoQuirks,
        /* namespaces = */ Default::default(),
        /* error_reporter = */ None,
        /* use_counters = */ None,
        /* attr_tainted_regions = */ Default::default(),
    )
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
                    ParsingMode::DEFAULT,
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

#[test]
fn ruby_values() {
    set_pref!("layout.css.display-ruby.enabled", true);
    set_pref!("layout.css.ruby.enabled", true);
    assert_eq!(specified("display", "ruby-text"), "ruby-text");
    assert_eq!(specified("ruby-position", "under"), "under");
    assert_eq!(specified("text-justify", "ruby"), "ruby");
}

#[test]
fn system_font() {
    set_pref!("layout.css.font-variant-emoji.enabled", true);
    const LONGHANDS: &[&str] = &[
        "font-family",
        "font-size",
        "font-style",
        "font-variant-caps",
        "font-variant-emoji",
        "font-weight",
        "line-height",
    ];

    for font in [
        "caption",
        "icon",
        "menu",
        "message-box",
        "small-caption",
        "status-bar",
    ] {
        let block = parse_declarations(&format!("font-variant: small-caps; font: {font}"));
        assert_eq!(serialize(&block, "font"), font);
        assert_eq!(serialize(&block, "font-variant"), "");
        for longhand in LONGHANDS {
            assert_eq!(serialize(&block, longhand), "", "{longhand}");
        }
        let mut css = CssString::new();
        block.to_css(&mut css).unwrap();
        assert_eq!(css.to_string(), format!("font: {font};"));
    }

    // Overriding any longhand makes the shorthand unserializable, even with the initial value.
    let block = parse_declarations("font: menu; line-height: normal");
    assert_eq!(serialize(&block, "font"), "");
    assert_eq!(serialize(&block, "line-height"), "normal");
    assert_eq!(serialize(&block, "font-size"), "");

    let block = parse_declarations("all: initial; font: menu");
    assert_eq!(serialize(&block, "all"), "");
    assert_eq!(serialize(&block, "font"), "menu");

    assert_eq!(specified("font", "menu serif"), "");
    assert_eq!(specified("font", "initial"), "initial");
}

#[test]
fn generic_font_families() {
    set_pref!("layout.css.extended-generic-font-families.enabled", true);
    // The font shorthand resets font-variant-emoji, so this can't change while the test runs.
    set_pref!("layout.css.font-variant-emoji.enabled", true);
    for family in [
        "math",
        "ui-serif",
        "ui-sans-serif",
        "ui-monospace",
        "ui-rounded",
        "generic(fangsong)",
        "generic(kai)",
        "generic(khmer-mul)",
        "generic(nastaliq)",
        "-webkit-generic(kai)",
        "fangsong",
        "\"ui-serif\"",
        "\"generic(kai)\"",
    ] {
        assert_eq!(specified("font-family", family), family);
        assert_eq!(
            specified("font", &format!("1px {family}")),
            format!("1px {family}")
        );
    }
    for family in ["generic(unknown)", "generic(kai extra)", "generic()"] {
        assert_eq!(specified("font-family", family), "", "{family}");
    }
    // A generic family isn't a <family-name>.
    assert!(rules("@font-feature-values generic(kai) {}").is_empty());
}

#[test]
fn font_size_adjust_from_font() {
    use crate::values::computed::ToComputedValue;
    use crate::values::computed::font::FontSizeAdjust;
    use crate::values::generics::NonNegative;
    use crate::values::specified::font::{FontSizeAdjust as Specified, FontSizeAdjustFactor};

    let device = device();
    Context::for_media_query_evaluation(&device, QuirksMode::NoQuirks, |context| {
        assert_eq!(
            Specified::ExHeight(FontSizeAdjustFactor::FromFont).to_computed_value(context),
            FontSizeAdjust::ExHeight(NonNegative(0.5))
        );
        // The test font doesn't have a cap-height.
        assert_eq!(
            Specified::CapHeight(FontSizeAdjustFactor::FromFont).to_computed_value(context),
            FontSizeAdjust::None
        );
    });
}

#[test]
fn display_keywords() {
    use crate::values::specified::Display;
    use crate::values::specified::box_::{DisplayInside, DisplayOutside};

    set_pref!("layout.css.display-layout-function.enabled", true);
    set_pref!("layout.css.display-run-in.enabled", true);
    for (value, expected) in [
        ("run-in", "run-in"),
        ("run-in flow", "run-in"),
        ("flow-root run-in", "run-in flow-root"),
        ("run-in flex", "run-in flex"),
        ("list-item run-in", "run-in list-item"),
        ("run-in inline", ""),
        ("layout(masonry)", "block"),
        ("layout()", ""),
        ("layout(masonry) flex", ""),
        ("layout(inherit)", ""),
    ] {
        assert_eq!(specified("display", value), expected, "{value}");
    }

    let url_data = url_data();
    let context = parser_context(&url_data);
    let run_in = Display::parse(&context, &mut Parser::new("run-in flex")).unwrap();
    assert_eq!(run_in.outside(), DisplayOutside::RunIn);
    assert_eq!(run_in.inside(), DisplayInside::Flex);
    assert_eq!(run_in.equivalent_block_display(false), Display::Flex);
}

#[test]
fn pref_gated_properties() {
    set_pref!("layout.css.background-attachment.local.enabled", true);
    set_pref!("layout.css.break-properties.enabled", true);
    set_pref!("layout.css.columns.enabled", true);
    set_pref!("layout.css.image-orientation.enabled", true);
    set_pref!("layout.css.scroll-snap.enabled", true);
    set_pref!("layout.css.scrollbar-gutter.enabled", true);
    for (property, value) in [
        ("background-attachment", "local"),
        ("break-after", "column"),
        ("break-before", "page"),
        ("break-inside", "avoid-column"),
        ("column-fill", "auto"),
        ("image-orientation", "none"),
        ("scroll-snap-align", "start end"),
        ("scroll-snap-stop", "always"),
        ("scroll-snap-type", "x mandatory"),
        ("scrollbar-gutter", "stable both-edges"),
    ] {
        assert_eq!(specified(property, value), value, "{property}");
    }
}

#[test]
fn servo_only_properties() {
    set_pref!("layout.css.hanging-punctuation.enabled", true);
    set_pref!("layout.css.object-view-box.enabled", true);
    set_pref!("layout.css.overlay.enabled", true);
    set_pref!("layout.css.scroll-markers.enabled", true);
    set_pref!("layout.css.text-spacing-trim.enabled", true);
    for (property, value, expected) in [
        ("hanging-punctuation", "last", "last"),
        ("hanging-punctuation", "first", ""),
        ("object-view-box", "none", "none"),
        ("object-view-box", "inset(10px 20%)", "inset(10px 20%)"),
        (
            "object-view-box",
            "xywh(0px 1px 2px 3px)",
            "xywh(0px 1px 2px 3px)",
        ),
        ("object-view-box", "circle()", ""),
        ("object-view-box", "border-box", ""),
        ("overlay", "auto", "auto"),
        ("scroll-marker-group", "after", "after"),
        ("text-spacing-trim", "trim-both", "trim-both"),
        ("text-spacing-trim", "space-first", "space-first"),
    ] {
        assert_eq!(specified(property, value), expected, "{property}: {value}");
    }
}

#[test]
fn initial_letter() {
    use crate::values::computed::ToComputedValue;
    use crate::values::specified::text::InitialLetter;
    use style_traits::ToCss;

    set_pref!("layout.css.initial-letter.enabled", true);
    let device = device();
    let url_data = url_data();
    let parser_context = parser_context(&url_data);
    Context::for_media_query_evaluation(&device, QuirksMode::NoQuirks, |context| {
        for (value, expected, computed) in [
            ("normal", "normal", "normal"),
            ("2.6", "2.6", "2.6 2"),
            ("drop 2.6", "2.6 drop", "2.6 2"),
            ("2.6 drop", "2.6 drop", "2.6 2"),
            ("raise 2.6", "2.6 raise", "2.6 1"),
            ("2.6 4", "2.6 4", "2.6 4"),
        ] {
            assert_eq!(specified("initial-letter", value), expected);
            let value = InitialLetter::parse(&parser_context, &mut Parser::new(value)).unwrap();
            assert_eq!(value.to_computed_value(context).to_css_string(), computed);
        }
    });
    for value in ["0.5", "2 0", "drop", "2 3 drop", "drop 2 3", "drop 2 raise"] {
        assert_eq!(specified("initial-letter", value), "", "{value}");
    }
}

#[test]
fn random_key_of_alias() {
    let property = parse_declarations("animation-delay: random(1s, 2s)");
    let alias = parse_declarations("-webkit-animation-delay: random(1s, 2s)");
    assert_eq!(property.len(), 1);
    assert_eq!(property.declarations(), alias.declarations());
}

#[test]
fn color_media_features() {
    let device = device();
    for (query, expected) in [
        ("(color)", true),
        ("(color: 8)", true),
        ("(min-color: 0)", true),
        ("(color > 8)", false),
        ("(monochrome)", false),
        ("(monochrome: 0)", true),
        ("(min-monochrome: 1)", false),
    ] {
        let url_data = url_data();
        let mut context = parser_context(&url_data);
        let list = MediaList::parse(&mut context, &mut Parser::new(query));
        let result = list.evaluate(
            &device,
            QuirksMode::NoQuirks,
            &mut CustomMediaEvaluator::none(),
        );
        assert_eq!(result, expected, "{query}");
    }
}

#[test]
fn used_color_scheme() {
    use crate::values::specified::color::ColorSchemeFlags;
    let mut device = device();
    for (preference, supported, expected) in [
        // Without a color-scheme, the preference of the user doesn't matter.
        (PrefersColorScheme::Dark, ColorSchemeFlags::empty(), false),
        (PrefersColorScheme::Dark, ColorSchemeFlags::LIGHT, false),
        (PrefersColorScheme::Light, ColorSchemeFlags::DARK, true),
        (
            PrefersColorScheme::Dark,
            ColorSchemeFlags::LIGHT | ColorSchemeFlags::DARK,
            true,
        ),
        (
            PrefersColorScheme::Light,
            ColorSchemeFlags::LIGHT | ColorSchemeFlags::DARK,
            false,
        ),
    ] {
        device.set_color_scheme(preference);
        assert_eq!(
            device.is_dark_color_scheme(supported),
            expected,
            "{supported:?}"
        );
    }
}

#[test]
fn marker_properties() {
    use crate::properties::{LonghandId, PropertyFlags};
    for (longhand, expected) in [
        (LonghandId::LetterSpacing, true),
        (LonghandId::TabSize, true),
        (LonghandId::WordSpacing, true),
        (LonghandId::Visibility, true),
        (LonghandId::Display, false),
    ] {
        let applies = longhand.flags().contains(PropertyFlags::APPLIES_TO_MARKER);
        assert_eq!(applies, expected, "{longhand:?}");
    }
}

#[test]
fn invalidation_ignores_descendants_of_unstyled_elements() {
    use crate::data::ElementData;
    use crate::invalidation::element::state_and_attributes::should_process_descendants;
    assert!(!should_process_descendants(&ElementData::default()));
}
