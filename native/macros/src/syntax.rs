//! What a `merge_type!` block looks like. It is almost Rust, but `class`,
//! `export impl` and `virtual fn` are not, so the items are parsed by hand.

use proc_macro2::Span;
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::{Attribute, Error, Expr, Ident, LitStr, Path, Result, Signature, Token, Type, token};

pub struct Block {
    pub attrs: Vec<Attribute>,
    pub vis: syn::Visibility,
    pub is_class: bool,
    pub ident: Ident,
    /// The parent, then the interfaces.
    pub bases: Vec<Base>,
    pub fields: Vec<Field>,
    pub impls: Vec<Impl>,
}

/// A type as a Rust path or as the name it has in C#.
#[derive(Clone)]
pub enum Base {
    Path(Box<Type>),
    Name(LitStr),
}

pub struct Field {
    pub attrs: Vec<Attribute>,
    pub vis: syn::Visibility,
    pub is_static: bool,
    pub ident: Ident,
    pub ty: Type,
    pub default: Option<Expr>,
}

pub struct Impl {
    pub attrs: Vec<Attribute>,
    /// Of a `trait impl`
    pub of_trait: Option<Path>,
    pub methods: Vec<Method>,
}

pub struct Method {
    pub attrs: Vec<Attribute>,
    pub vis: syn::Visibility,
    pub is_virtual: bool,
    pub sig: Signature,
    /// `: base(..)`
    pub base: Option<(Span, Punctuated<Expr, Token![,]>)>,
    pub body: syn::Block,
}

/// The next word, reserved or not.
fn word(input: ParseStream) -> String {
    let ahead = input.fork();
    Ident::parse_any(&ahead).map_or(String::new(), |word| word.to_string())
}

fn expect(input: ParseStream, expected: &str) -> Result<Ident> {
    if word(input) == expected {
        Ident::parse_any(input)
    } else {
        Err(input.error(format!("expected `{expected}`")))
    }
}

impl Parse for Block {
    fn parse(input: ParseStream) -> Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis = input.parse()?;
        let is_class = match word(input).as_str() {
            "class" => true,
            "struct" => false,
            _ => return Err(input.error("expected `class` or `struct`")),
        };
        Ident::parse_any(input)?;
        let ident: Ident = input.parse()?;
        if input.peek(Token![<]) {
            return Err(input.error("a declared type cannot be generic"));
        }
        let mut bases = Vec::new();
        if input.parse::<Option<Token![:]>>()?.is_some() {
            loop {
                bases.push(input.parse()?);
                if input.parse::<Option<Token![,]>>()?.is_none() || input.peek(token::Brace) {
                    break;
                }
            }
        }
        let fields = if input.parse::<Option<Token![;]>>()?.is_some() {
            Vec::new()
        } else {
            if !input.peek(token::Brace) {
                return Err(input.error("expected the fields in `{ }`, or `;`"));
            }
            let content;
            syn::braced!(content in input);
            let fields = content.parse_terminated(Field::parse, Token![,])?;
            fields.into_iter().collect()
        };
        let mut impls = Vec::new();
        while !input.is_empty() {
            impls.push(Impl::parse(input, &ident)?);
        }
        Ok(Self {
            attrs,
            vis,
            is_class,
            ident,
            bases,
            fields,
            impls,
        })
    }
}

impl Parse for Base {
    fn parse(input: ParseStream) -> Result<Self> {
        if input.peek(LitStr) {
            return Ok(Self::Name(input.parse()?));
        }
        let path: Path = input.parse()?;
        let ty = Type::Path(syn::TypePath { qself: None, path });
        Ok(Self::Path(Box::new(ty)))
    }
}

impl Parse for Field {
    fn parse(input: ParseStream) -> Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis = input.parse()?;
        let is_static = input.parse::<Option<Token![static]>>()?.is_some();
        let ident = input.parse()?;
        input.parse::<Token![:]>()?;
        let ty = input.parse()?;
        let default = match input.parse::<Option<Token![=]>>()? {
            Some(_) => Some(input.parse()?),
            None => None,
        };
        Ok(Self {
            attrs,
            vis,
            is_static,
            ident,
            ty,
            default,
        })
    }
}

impl Impl {
    fn parse(input: ParseStream, ty: &Ident) -> Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let is_trait = match word(input).as_str() {
            "export" => false,
            "trait" => true,
            _ => {
                return Err(input.error(
                    "expected `export impl` or `trait impl`; ordinary Rust items, \
                     such as a plain `impl`, go outside of the block",
                ));
            }
        };
        Ident::parse_any(input)?;
        input.parse::<Token![impl]>()?;
        let of_trait = if is_trait {
            let path = input.parse()?;
            input.parse::<Token![for]>()?;
            Some(path)
        } else {
            None
        };
        let target: Ident = input.parse()?;
        if target != *ty {
            return Err(Error::new(target.span(), format!("expected `{ty}`")));
        }
        let content;
        syn::braced!(content in input);
        let mut methods = Vec::new();
        while !content.is_empty() {
            methods.push(content.parse()?);
        }
        Ok(Self {
            attrs,
            of_trait,
            methods,
        })
    }
}

impl Parse for Method {
    fn parse(input: ParseStream) -> Result<Self> {
        let attrs = input.call(Attribute::parse_outer)?;
        let vis = input.parse()?;
        let is_virtual = word(input) == "virtual";
        if is_virtual {
            Ident::parse_any(input)?;
        }
        if word(input) == "new" {
            return Err(input.error(
                "`new` is not needed: `virtual fn` always gets a slot of its own. To \
                 override a method, use `trait impl` or `#[merge(overrides = \"..\")]`",
            ));
        }
        let sig: Signature = input.parse()?;
        let base = if input.parse::<Option<Token![:]>>()?.is_some() {
            let span = expect(input, "base")?.span();
            let content;
            syn::parenthesized!(content in input);
            Some((span, content.parse_terminated(Expr::parse, Token![,])?))
        } else {
            None
        };
        Ok(Self {
            attrs,
            vis,
            is_virtual,
            sig,
            base,
            body: input.parse()?,
        })
    }
}
