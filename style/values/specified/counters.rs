/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! Specified types for counter properties.

use crate::counter_style::CounterStyle;
use crate::derives::*;
use crate::parser::{Parse, ParserContext};
use crate::values::CustomIdent;
use crate::values::computed::{Context, ToComputedValue};
use crate::values::generics::counters as generics;
use crate::values::generics::counters::CounterPair;
use crate::values::specified::Integer;
use crate::values::specified::image::Image;
use cssparser::{Parser, Token, match_ignore_ascii_case};
use selectors::parser::SelectorParseErrorKind;
use style_traits::{ParseError, StyleParseErrorKind};

/// The specified value of a counter.
///
/// Counters are 64-bit so that incrementing or decrementing them from any 32-bit start value
/// (which is what `<ol start>` can represent) doesn't overflow.
#[derive(Clone, Debug, MallocSizeOf, PartialEq, SpecifiedValueInfo, ToCss, ToShmem)]
pub enum CounterInteger {
    /// An integer literal, or `i64::MIN` for a `reversed()` counter without a value.
    Literal(i64),
    /// Any other `<integer>`, like a `calc()` expression.
    Integer(Integer),
}

impl PartialEq<i64> for CounterInteger {
    fn eq(&self, other: &i64) -> bool {
        matches!(*self, Self::Literal(value) if value == *other)
    }
}

impl ToComputedValue for CounterInteger {
    type ComputedValue = i64;

    fn to_computed_value(&self, context: &Context) -> i64 {
        match *self {
            Self::Literal(value) => value,
            Self::Integer(ref integer) => integer.to_computed_value(context).into(),
        }
    }

    fn from_computed_value(computed: &i64) -> Self {
        Self::Literal(*computed)
    }
}

impl Parse for CounterInteger {
    fn parse(context: &ParserContext, input: &mut Parser) -> Result<Self, ParseError> {
        input.skip_whitespace();
        let start = input.position();
        let literal = input.try_parse(|input| match *input.next()? {
            Token::Number {
                int_value: Some(clamped),
                ..
            } => Ok(clamped),
            _ => Err(ParseError::unexpected_token()),
        });
        let Ok(clamped) = literal else {
            return Ok(Self::Integer(Integer::parse(context, input)?));
        };
        // The token only has the value clamped to 32 bits, so parse its text again. That can only
        // fail due to overflow.
        let value = input.slice_from(start).parse().unwrap_or(if clamped < 0 {
            i64::MIN
        } else {
            i64::MAX
        });
        // The spec says that values must be clamped to the valid range, and we reserve i64::MIN as
        // an internal magic value.
        // https://drafts.csswg.org/css-lists/#auto-numbering
        Ok(Self::Literal(value.max(i64::MIN + 1)))
    }
}

#[derive(PartialEq)]
enum CounterType {
    Increment,
    Set,
    Reset,
}

impl CounterType {
    fn default_value(&self) -> i64 {
        match *self {
            Self::Increment => 1,
            Self::Reset | Self::Set => 0,
        }
    }
}

/// A specified value for the `counter-increment` property.
pub type CounterIncrement = generics::GenericCounterIncrement<CounterInteger>;

impl Parse for CounterIncrement {
    fn parse(context: &ParserContext, input: &mut Parser) -> Result<Self, ParseError> {
        Ok(Self::new(parse_counters(
            context,
            input,
            CounterType::Increment,
        )?))
    }
}

/// A specified value for the `counter-set` property.
pub type CounterSet = generics::GenericCounterSet<CounterInteger>;

impl Parse for CounterSet {
    fn parse(context: &ParserContext, input: &mut Parser) -> Result<Self, ParseError> {
        Ok(Self::new(parse_counters(context, input, CounterType::Set)?))
    }
}

/// A specified value for the `counter-reset` property.
pub type CounterReset = generics::GenericCounterReset<CounterInteger>;

impl Parse for CounterReset {
    fn parse(context: &ParserContext, input: &mut Parser) -> Result<Self, ParseError> {
        Ok(Self::new(parse_counters(
            context,
            input,
            CounterType::Reset,
        )?))
    }
}

fn parse_counters(
    context: &ParserContext,
    input: &mut Parser,
    counter_type: CounterType,
) -> Result<Vec<CounterPair<CounterInteger>>, ParseError> {
    if input
        .try_parse(|input| input.expect_ident_matching("none"))
        .is_ok()
    {
        return Ok(vec![]);
    }

    let mut counters = Vec::new();
    loop {
        let (name, is_reversed) = match input.next() {
            Ok(Token::Ident(ident)) => (CustomIdent::from_ident(ident, &["none"])?, false),
            Ok(Token::Function(name))
                if counter_type == CounterType::Reset && name.eq_ignore_ascii_case("reversed") =>
            {
                input
                    .parse_nested_block(|input| Ok((CustomIdent::parse(input, &["none"])?, true)))?
            },
            Ok(..) => {
                return Err(ParseError::unexpected_token());
            },
            Err(_) => break,
        };

        let value = input
            .try_parse(|input| CounterInteger::parse(context, input))
            .unwrap_or_else(|_| {
                CounterInteger::Literal(if is_reversed {
                    i64::MIN
                } else {
                    counter_type.default_value()
                })
            });
        counters.push(CounterPair {
            name,
            value,
            is_reversed,
        });
    }

    if !counters.is_empty() {
        Ok(counters)
    } else {
        Err(ParseError::custom(StyleParseErrorKind::UnspecifiedError))
    }
}

/// The specified value for the `content` property.
pub type Content = generics::GenericContent<Image>;

/// The specified value for a content item in the `content` property.
pub type ContentItem = generics::GenericContentItem<Image>;

impl Content {
    fn parse_counter_style(context: &ParserContext, input: &mut Parser) -> CounterStyle {
        use crate::counter_style::CounterStyleParsingFlags;
        input
            .try_parse(|input| {
                input.expect_comma()?;
                CounterStyle::parse(context, input, CounterStyleParsingFlags::empty())
            })
            .unwrap_or_else(|_| CounterStyle::decimal())
    }
}

impl Parse for Content {
    // normal | none | [ <string> | <counter> | open-quote | close-quote | no-open-quote |
    // no-close-quote ]+
    #[cfg_attr(feature = "servo", allow(unused_mut))]
    fn parse(context: &ParserContext, input: &mut Parser) -> Result<Self, ParseError> {
        if input
            .try_parse(|input| input.expect_ident_matching("normal"))
            .is_ok()
        {
            return Ok(generics::Content::Normal);
        }
        if input
            .try_parse(|input| input.expect_ident_matching("none"))
            .is_ok()
        {
            return Ok(generics::Content::None);
        }

        let mut items = thin_vec::ThinVec::new();
        let mut alt_start = None;
        loop {
            if alt_start.is_none()
                && let Ok(image) = input.try_parse(|i| Image::parse_forbid_none(context, i))
            {
                items.push(generics::ContentItem::Image(image));
                continue;
            }
            let Ok(t) = input.next() else { break };
            match *t {
                Token::QuotedString(ref value) => {
                    items.push(generics::ContentItem::String(
                        value.as_ref().to_owned().into(),
                    ));
                },
                Token::Function(ref name) => {
                    // FIXME(emilio): counter() / counters() should be valid per spec past
                    // the alt marker, but it's likely non-trivial to support and other
                    // browsers don't support it either, so restricting it for now.
                    let result = match_ignore_ascii_case! { &name,
                        "counter" if alt_start.is_none() => input.parse_nested_block(|input| {
                            let name = CustomIdent::parse(input, &[])?;
                            let style = Content::parse_counter_style(context, input);
                            Ok(generics::ContentItem::Counter(name, style))
                        }),
                        "counters" if alt_start.is_none() => input.parse_nested_block(|input| {
                            let name = CustomIdent::parse(input, &[])?;
                            input.expect_comma()?;
                            let separator = input.expect_string()?.as_ref().to_owned().into();
                            let style = Content::parse_counter_style(context, input);
                            Ok(generics::ContentItem::Counters(name, separator, style))
                        }),
                        _ => {
                            use style_traits::StyleParseErrorKind;
                            return Err(ParseError::custom(
                                StyleParseErrorKind::UnexpectedFunction,
                            ))
                        }
                    }?;
                    items.push(result);
                },
                Token::Ident(ref ident) if alt_start.is_none() => {
                    items.push(match_ignore_ascii_case! { &ident,
                        "open-quote" => generics::ContentItem::OpenQuote,
                        "close-quote" => generics::ContentItem::CloseQuote,
                        "no-open-quote" => generics::ContentItem::NoOpenQuote,
                        "no-close-quote" => generics::ContentItem::NoCloseQuote,
                        #[cfg(feature = "gecko")]
                        "-moz-label-content" if context.chrome_rules_enabled() => {
                            generics::ContentItem::MozLabelContent
                        },
                        _ =>{
                            return Err(ParseError::custom(
                                SelectorParseErrorKind::UnexpectedIdent
                            ));
                        }
                    });
                },
                Token::Delim('/')
                    if alt_start.is_none()
                        && !items.is_empty()
                        && crate::pref!("layout.css.content.alt-text.enabled", gecko = true) =>
                {
                    alt_start = Some(items.len());
                },
                _ => return Err(ParseError::unexpected_token()),
            }
        }
        if items.is_empty() {
            return Err(ParseError::custom(StyleParseErrorKind::UnspecifiedError));
        }
        let alt_start = alt_start.unwrap_or(items.len());
        Ok(generics::Content::Items(generics::GenericContentItems {
            items,
            alt_start,
        }))
    }
}
