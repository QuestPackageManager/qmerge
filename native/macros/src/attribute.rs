//! `#[attribute(Type(1, "a", Name = value))]`: a C# attribute, written like in
//! C#. With `property:` in front, on a `get_X` or `set_X`, it is one of the
//! property.

use crate::names::Names;
use crate::syntax::Base;
use merge_data::{AttributeValue as Value, CustomAttribute};
use serde_json::Number;
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser};
use syn::{Attribute, Error, Expr, ExprLit, Ident, Lit, LitStr, Result, Token, Type, token};

#[derive(Default)]
pub struct Attributes {
    pub own: Vec<CustomAttribute>,
    pub of_property: Vec<CustomAttribute>,
}

pub fn read(attrs: &[Attribute], names: &mut Names) -> Result<Attributes> {
    let mut result = Attributes::default();
    for attr in attrs.iter().filter(|a| a.path().is_ident("attribute")) {
        let mut parse_one = |input: ParseStream| {
            let is_target =
                input.peek(Ident::peek_any) && input.peek2(Token![:]) && !input.peek2(Token![::]);
            let list = if is_target {
                let target = Ident::parse_any(input)?;
                if target != "property" {
                    return Err(Error::new(target.span(), "expected `property`"));
                }
                input.parse::<Token![:]>()?;
                &mut result.of_property
            } else {
                &mut result.own
            };
            list.push(one(input, names)?);
            Ok(())
        };
        let parser = |input: ParseStream| {
            while !input.is_empty() {
                parse_one(input)?;
                if !input.is_empty() {
                    input.parse::<Token![,]>()?;
                }
            }
            Ok(())
        };
        parser.parse2(attr.meta.require_list()?.tokens.clone())?;
    }
    Ok(result)
}

/// The attributes of anything but a method.
pub fn read_own(attrs: &[Attribute], names: &mut Names) -> Result<Vec<CustomAttribute>> {
    let attributes = read(attrs, names)?;
    if !attributes.of_property.is_empty() {
        let attr = attrs.iter().find(|a| a.path().is_ident("attribute"));
        let message = "`property:` belongs on a `get_X` or `set_X` method";
        return Err(Error::new_spanned(attr, message));
    }
    Ok(attributes.own)
}

/// A path without arguments in parentheses, or a string.
fn type_name(input: ParseStream, names: &mut Names) -> Result<usize> {
    if input.peek(LitStr) {
        return Ok(names.data.parse_type(&input.parse::<LitStr>()?.value()));
    }
    // As a type, the parentheses after it would belong to the path
    let path = input.parse::<syn::ExprPath>()?.path;
    let ty = Type::Path(syn::TypePath { qself: None, path });
    names.of_base(&Base::Path(Box::new(ty)))
}

fn one(input: ParseStream, names: &mut Names) -> Result<CustomAttribute> {
    let mut attribute = CustomAttribute {
        ty: type_name(input, names)?,
        arguments: Vec::new(),
        named: Default::default(),
    };
    if !input.peek(token::Paren) {
        return Ok(attribute);
    }
    let content;
    syn::parenthesized!(content in input);
    while !content.is_empty() {
        if content.peek(Ident::peek_any) && content.peek2(Token![=]) {
            let name = Ident::parse_any(&content)?;
            content.parse::<Token![=]>()?;
            let value = value(&content, names)?;
            let old = attribute.named.insert(name.unraw().to_string(), value);
            if old.is_some() {
                return Err(Error::new(name.span(), format!("`{name}` is there twice")));
            }
        } else if attribute.named.is_empty() {
            attribute.arguments.push(value(&content, names)?);
        } else {
            return Err(content.error("the constructor's arguments come before `Name = value`"));
        }
        if !content.is_empty() {
            content.parse::<Token![,]>()?;
        }
    }
    Ok(attribute)
}

fn value(input: ParseStream, names: &mut Names) -> Result<Value> {
    let word = Ident::parse_any(&input.fork()).map_or(String::new(), |w| w.to_string());
    let value = if word == "typeof" {
        Ident::parse_any(input)?;
        let content;
        syn::parenthesized!(content in input);
        let name = type_name(&content, names)?;
        if !content.is_empty() {
            return Err(content.error("`typeof` takes one type"));
        }
        Value::TypeOf { type_of: name }
    } else if word == "null" {
        Ident::parse_any(input)?;
        Value::Null
    } else if input.peek(token::Bracket) {
        let content;
        syn::bracketed!(content in input);
        let mut elements = Vec::new();
        while !content.is_empty() {
            elements.push(value(&content, names)?);
            if !content.is_empty() {
                content.parse::<Token![,]>()?;
            }
        }
        Value::Array(elements)
    } else {
        // Takes a following `as Type` with it
        return expression(&input.parse()?, names);
    };
    if input.parse::<Option<Token![as]>>()?.is_some() {
        let ty: Type = input.parse()?;
        return Ok(typed(names.of(&ty)?, value));
    }
    Ok(value)
}

/// `None`: JSON has no infinity.
fn float(value: f64) -> Option<Value> {
    Number::from_f64(value).map(Value::Number)
}

fn typed(ty: usize, value: Value) -> Value {
    let value = Box::new(value);
    Value::Typed { ty, value }
}

fn expression(expr: &Expr, names: &mut Names) -> Result<Value> {
    let error = || {
        Error::new_spanned(
            expr,
            "expected a literal, `null`, `typeof(Type)` or an array of them. Write an enum \
             member as its number, with `as Path::To::Enum` if the parameter is an `object`",
        )
    };
    Ok(match expr {
        Expr::Cast(cast) => {
            let value = expression(&cast.expr, names)?;
            typed(names.of(&cast.ty)?, value)
        }
        Expr::Group(group) => expression(&group.expr, names)?,
        Expr::Paren(paren) => expression(&paren.expr, names)?,
        Expr::Unary(unary) if matches!(unary.op, syn::UnOp::Neg(_)) => {
            match expression(&unary.expr, names)? {
                Value::Number(n) => match (n.as_i64(), n.as_f64()) {
                    (Some(n), _) => Value::Number((-n).into()),
                    (None, Some(n)) => float(-n).ok_or_else(error)?,
                    _ => return Err(error()),
                },
                _ => return Err(error()),
            }
        }
        Expr::Binary(binary) if matches!(binary.op, syn::BinOp::BitOr(_)) => {
            let sides = [&binary.left, &binary.right];
            let [left, right] = sides.map(|side| {
                expression(side, names).map(|value| match value {
                    Value::Number(n) => n.as_i64(),
                    _ => None,
                })
            });
            Value::Number((left?.ok_or_else(error)? | right?.ok_or_else(error)?).into())
        }
        Expr::Lit(ExprLit { lit, .. }) => match lit {
            Lit::Str(text) => Value::String(text.value()),
            Lit::Bool(bool) => Value::Bool(bool.value()),
            Lit::Float(literal) => float(literal.base10_parse()?).ok_or_else(error)?,
            Lit::Int(int) => match int.base10_parse::<i64>() {
                Ok(int) => Value::Number(int.into()),
                Err(_) => Value::Number(int.base10_parse::<u64>()?.into()),
            },
            Lit::Char(char) => match u16::try_from(u32::from(char.value())) {
                Ok(unit) => typed(names.data.parse_type("char"), Value::Number(unit.into())),
                Err(_) => return Err(Error::new(char.span(), "C# needs two `char`s for this")),
            },
            _ => return Err(error()),
        },
        _ => return Err(error()),
    })
}
