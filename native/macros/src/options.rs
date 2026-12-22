//! `#[merge(..)]`: strings, `key = value`, and words such as `sealed`.

use crate::syntax::Base;
use proc_macro2::Span;
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream, Parser};
use syn::punctuated::Punctuated;
use syn::{Attribute, Error, Ident, LitInt, LitStr, Result, Token};

type Words = &'static [(&'static str, u32)];

pub const TYPE_FLAGS: Words = &[
    ("public", 0x1),
    ("private", 0x0),
    ("sequential_layout", 0x8),
    ("abstract", 0x80),
    ("sealed", 0x100),
    ("specialname", 0x400),
    ("serializable", 0x2000),
    ("beforefieldinit", 0x10_0000),
];
pub const FIELD_FLAGS: Words = &[
    ("private", 0x1),
    ("famandassem", 0x2),
    ("assembly", 0x3),
    ("family", 0x4),
    ("famorassem", 0x5),
    ("public", 0x6),
    ("initonly", 0x20),
    ("notserialized", 0x80),
    ("specialname", 0x200),
];
pub const METHOD_FLAGS: Words = &[
    ("private", 0x1),
    ("famandassem", 0x2),
    ("assembly", 0x3),
    ("family", 0x4),
    ("famorassem", 0x5),
    ("public", 0x6),
    ("final", 0x20),
    ("hidebysig", 0x80),
    ("specialname", 0x800),
];

enum Value {
    Type(Base),
    /// Words and numbers with `|` in between
    Flags(Vec<Flag>),
}

enum Flag {
    Word(Ident),
    Number(LitInt),
}

enum Entry {
    Text(LitStr),
    Pair(Ident, Value),
    Word(Ident),
}

impl Parse for Flag {
    fn parse(input: ParseStream) -> Result<Self> {
        if input.peek(LitInt) {
            return Ok(Self::Number(input.parse()?));
        }
        Ok(Self::Word(Ident::parse_any(input)?))
    }
}

impl Parse for Entry {
    fn parse(input: ParseStream) -> Result<Self> {
        if input.peek(LitStr) {
            return Ok(Self::Text(input.parse()?));
        }
        let key = Ident::parse_any(input)?;
        if input.parse::<Option<Token![=]>>()?.is_none() {
            return Ok(Self::Word(key));
        }
        let value = if key == "flags" {
            let flags = Punctuated::<Flag, Token![|]>::parse_separated_nonempty(input)?;
            Value::Flags(flags.into_iter().collect())
        } else {
            Value::Type(input.parse()?)
        };
        Ok(Self::Pair(key, value))
    }
}

/// The options of one item. Take the known ones, then call `finish`.
pub struct Options {
    entries: Vec<Entry>,
}

/// Whether the macro handles an attribute itself.
pub fn is_own(attr: &Attribute) -> bool {
    attr.path().is_ident("merge") || attr.path().is_ident("attribute")
}

/// What to write in place of an option of merge-rs.
fn replacement(key: &str) -> Option<&'static str> {
    Some(match key {
        "parent" | "inherits" | "implements" | "interfaces" => {
            "write the parent and the interfaces after the name: `class Name : Parent, Interface`"
        }
        "ty" => "write `type = ..`",
        "attributes" => "write `flags = ..`",
        "type_enum" | "value_type" => "write `class` or `struct`",
        "size_offset" => "use `#[merge(native)]` fields",
        "symbol" | "iflags" => "it is not needed",
        "newslot" | "virtual" => "write `virtual fn`",
        "static" => "write `static` in front of a field, and no `self` in a method",
        _ => return None,
    })
}

impl Options {
    pub fn read(attrs: &[Attribute]) -> Result<Self> {
        let mut entries = Vec::new();
        for attr in attrs.iter().filter(|a| a.path().is_ident("merge")) {
            let parser = Punctuated::<Entry, Token![,]>::parse_terminated;
            entries.extend(parser.parse2(attr.meta.require_list()?.tokens.clone())?);
        }
        for (i, entry) in entries.iter().enumerate() {
            if let Entry::Pair(key, _) = entry
                && entries[..i]
                    .iter()
                    .any(|e| matches!(e, Entry::Pair(k, _) if k == key))
            {
                return Err(Error::new(key.span(), format!("`{key}` is there twice")));
            }
        }
        Ok(Self { entries })
    }

    fn take(&mut self, name: &str) -> Option<(Ident, Value)> {
        let is_it = |e: &Entry| matches!(e, Entry::Pair(key, _) if key == name);
        let index = self.entries.iter().position(is_it)?;
        match self.entries.remove(index) {
            Entry::Pair(key, value) => Some((key, value)),
            _ => None,
        }
    }

    pub fn take_type(&mut self, name: &str) -> Option<Base> {
        match self.take(name)?.1 {
            Value::Type(ty) => Some(ty),
            Value::Flags(_) => None,
        }
    }

    pub fn take_text(&mut self, name: &str) -> Result<Option<LitStr>> {
        match self.take(name) {
            None => Ok(None),
            Some((_, Value::Type(Base::Name(text)))) => Ok(Some(text)),
            Some((key, _)) => Err(Error::new(key.span(), "expected a string")),
        }
    }

    /// The next string without a key.
    pub fn take_first_text(&mut self) -> Option<LitStr> {
        let is_text = |e: &Entry| matches!(e, Entry::Text(_));
        let index = self.entries.iter().position(is_text)?;
        match self.entries.remove(index) {
            Entry::Text(text) => Some(text),
            _ => None,
        }
    }

    pub fn take_word(&mut self, name: &str) -> Option<Span> {
        let is_it = |e: &Entry| matches!(e, Entry::Word(word) if word == name);
        let index = self.entries.iter().position(is_it)?;
        match self.entries.remove(index) {
            Entry::Word(word) => Some(word.span()),
            _ => None,
        }
    }

    /// `flags = ..` replaces everything. Words are added to the default, but
    /// one for the access (the bits of `access`) replaces the default access.
    pub fn take_flags(&mut self, words: Words, access: u32, default: u32) -> Result<u32> {
        let find = |word: &Ident| {
            let found = words.iter().find(|(name, _)| word == name);
            found.map(|&(_, bits)| bits).ok_or_else(|| {
                let names: Vec<_> = words.iter().map(|&(name, _)| name).collect();
                let help = match replacement(&word.to_string()) {
                    Some(help) => help.to_string(),
                    None => format!("known are {}", names.join(", ")),
                };
                Error::new(word.span(), format!("unknown option `{word}`: {help}"))
            })
        };
        let mut flags = default;
        for entry in std::mem::take(&mut self.entries) {
            match entry {
                Entry::Word(word) => {
                    let bits = find(&word)?;
                    if bits & !access == 0 {
                        flags &= !access;
                    }
                    flags |= bits;
                }
                other => self.entries.push(other),
            }
        }
        if let Some((_, Value::Flags(list))) = self.take("flags") {
            flags = 0;
            for flag in list {
                flags |= match flag {
                    Flag::Word(word) => find(&word)?,
                    Flag::Number(number) => number.base10_parse()?,
                };
            }
        }
        Ok(flags)
    }

    /// An error for whatever is left.
    pub fn finish(self) -> Result<()> {
        let mut errors = self.entries.iter().map(|entry| match entry {
            Entry::Text(text) => Error::new(text.span(), "this string needs a key"),
            Entry::Pair(key, _) | Entry::Word(key) => {
                let message = match replacement(&key.to_string()) {
                    Some(help) => format!("`{key}` is not an option here: {help}"),
                    None => format!("`{key}` is not an option here"),
                };
                Error::new(key.span(), message)
            }
        });
        let Some(mut first) = errors.next() else {
            return Ok(());
        };
        first.extend(errors);
        Err(first)
    }
}
