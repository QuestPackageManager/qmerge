//! Rust types as entries of the mod data's tables.
//!
//! The macro only sees how a type is written, which may be an alias or a
//! renamed import. So it leaves a hole for each name, and the compiler fills
//! it in from the type's `libil2cpp::Type` impl.

use crate::syntax::Base;
use merge_data::MergeModData;
use proc_macro2::{TokenStream, TokenTree};
use quote::{ToTokens, quote, quote_spanned};
use syn::spanned::Spanned;
use syn::{Error, GenericArgument, Ident, PathArguments, Result, Type};

// Around the number of a hole. Neither is a character of any script.
const OPEN: char = '\u{E000}';
const CLOSE: char = '\u{E001}';

pub struct Names {
    /// The declared type, for `Self`.
    own: Ident,
    /// With holes in the names of types
    pub data: MergeModData,
    /// Constant expressions of type `&str`.
    holes: Vec<TokenStream>,
    /// Statements that only compile if the types are right.
    pub checks: Vec<TokenStream>,
}

/// Rust's name for a primitive, and il2cpp's.
const PRIMITIVES: &[(&str, &str)] = &[
    ("bool", "bool"),
    ("i8", "sbyte"),
    ("u8", "byte"),
    ("i16", "int16"),
    ("u16", "uint16"),
    ("i32", "int32"),
    ("u32", "uint32"),
    ("i64", "int64"),
    ("u64", "uint64"),
    ("f32", "float"),
    ("f64", "double"),
    ("isize", "intptr"),
    ("usize", "uintptr"),
];

pub fn primitive(ty: &Type) -> Option<&'static str> {
    let Type::Path(path) = ty else { return None };
    let ident = path.path.get_ident()?;
    let found = PRIMITIVES.iter().find(|(rust, _)| ident == rust);
    found.map(|&(_, name)| name)
}

/// The last name in a path, with its generic arguments.
fn last(ty: &Type) -> Option<(String, Vec<&Type>)> {
    let Type::Path(path) = ty else { return None };
    let segment = path.path.segments.last()?;
    let arguments = match &segment.arguments {
        PathArguments::AngleBracketed(list) => list
            .args
            .iter()
            .filter_map(|argument| match argument {
                GenericArgument::Type(ty) => Some(ty),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    Some((segment.ident.to_string(), arguments))
}

/// `T` of a `Result<T>`.
pub fn result_of(ty: &Type) -> Option<&Type> {
    match last(ty)? {
        (name, arguments) if name == "Result" => arguments.first().copied(),
        _ => None,
    }
}

impl Names {
    pub fn new(own: Ident, assembly: &str) -> Self {
        Self {
            own,
            data: MergeModData::new(assembly),
            holes: Vec::new(),
            checks: Vec::new(),
        }
    }

    fn hole(&mut self, value: TokenStream) -> String {
        self.holes.push(value);
        format!("{OPEN}{}{CLOSE}", self.holes.len() - 1)
    }

    /// The type of a field, a parameter or a result, which holds a value of it.
    pub fn of_value(&mut self, ty: &Type) -> Result<usize> {
        let ty = self.without_self(ty)?;
        let by_value = !matches!(ty, Type::Ptr(_)) && last(&ty).is_none_or(|l| !is_by_ref(&l.0));
        let name = self.of(&ty)?;
        if by_value && primitive(&ty).is_none() {
            let check = quote_spanned!(ty.span()=>
                ::qmerge_rs::__private::holds_value::<#ty>();
            );
            self.checks.push(check);
        }
        Ok(name)
    }

    /// The result of a method.
    pub fn of_result(&mut self, ty: Option<&Type>) -> Result<usize> {
        match ty {
            None => Ok(self.data.parse_type("void")),
            Some(Type::Tuple(tuple)) if tuple.elems.is_empty() => Ok(self.data.parse_type("void")),
            Some(ty) => self.of_value(ty),
        }
    }

    pub fn of_base(&mut self, base: &Base) -> Result<usize> {
        match base {
            Base::Name(name) => Ok(self.data.parse_type(&name.value())),
            Base::Path(ty) => self.of(ty),
        }
    }

    /// The type itself: what `Gc<T>` points to is a `T`.
    pub fn of(&mut self, ty: &Type) -> Result<usize> {
        let ty = &self.without_self(ty)?;
        if let Some(name) = primitive(ty) {
            return Ok(self.data.parse_type(name));
        }
        match ty {
            Type::Paren(inner) => return self.of(&inner.elem),
            Type::Group(inner) => return self.of(&inner.elem),
            Type::Ptr(pointer) => {
                if last(&pointer.elem).is_some_and(|l| l.0 == "c_void") {
                    return Ok(self.data.parse_type("void*"));
                }
                let target = self.of(&pointer.elem)?;
                return Ok(self.data.pointer_to(target));
            }
            _ => {}
        }
        let help = match ty {
            Type::Path(path) if path.qself.is_none() => None,
            Type::Reference(_) => Some("write `Gc<T>` for an object and `ByRef<T>` for a `ref`"),
            Type::Array(_) | Type::Slice(_) => Some("write `Gc<Il2CppArray<T>>`"),
            _ => Some("name its type with `#[merge(type = \"Namespace.Name\")]`"),
        };
        if let Some(help) = help {
            return Err(Error::new_spanned(
                ty,
                format!("C# has no such type: {help}"),
            ));
        }
        let (name, arguments) = last(ty).unwrap_or_default();
        match (name.as_str(), arguments.as_slice()) {
            ("Gc" | "NonNullGc", [inner]) => return self.of(inner),
            ("Il2CppArray", [element]) => {
                let element = self.of(element)?;
                return Ok(self.data.array_of(element));
            }
            (name, [inner]) if is_by_ref(name) => {
                let target = self.of(inner)?;
                return Ok(self.data.reference_to(target));
            }
            ("char", []) => {
                return Err(Error::new_spanned(
                    ty,
                    "a `char` has 4 bytes in Rust and 2 in C#: use `#[merge(type = \"char\")]` \
                     with a `u16`",
                ));
            }
            _ => {}
        }

        let span = ty.span();
        let named = quote_spanned!(span=> <#ty as ::qmerge_rs::__private::Named>);
        let namespace = self.hole(quote!(#named::NAMESPACE));
        let class = self.hole(quote!(#named::CLASS_NAME));
        let class = self.data.type_def(&namespace, &class);
        if arguments.is_empty() {
            self.checks.push(quote_spanned!(span=>
                const _: () = ::core::assert!(
                    !::qmerge_rs::__private::is_generic(#named::CLASS_NAME),
                    "write out the generic arguments of this type, as only the source has them"
                );
            ));
            return Ok(self.data.type_of_def(class));
        }
        let arguments = arguments.iter().map(|argument| self.of(argument));
        let arguments = arguments.collect::<Result<Vec<_>>>()?;
        Ok(self.data.generic_instance(class, arguments))
    }

    /// With the declared type in place of `Self`.
    pub fn without_self(&self, ty: &Type) -> Result<Type> {
        fn replace(tokens: TokenStream, own: &Ident) -> TokenStream {
            let replace_one = |tree| match tree {
                TokenTree::Ident(ident) if ident == "Self" => {
                    TokenTree::Ident(Ident::new(&own.to_string(), ident.span()))
                }
                TokenTree::Group(group) => {
                    let inner = replace(group.stream(), own);
                    let mut new = proc_macro2::Group::new(group.delimiter(), inner);
                    new.set_span(group.span());
                    TokenTree::Group(new)
                }
                other => other,
            };
            tokens.into_iter().map(replace_one).collect()
        }
        syn::parse2(replace(ty.to_token_stream(), &self.own))
    }

    /// A text with holes, as `&str` expressions to put together.
    pub fn parts(&self, text: &str) -> Vec<TokenStream> {
        let mut parts = Vec::new();
        for (i, piece) in text.split([OPEN, CLOSE]).enumerate() {
            // Every other piece is a number
            match piece.parse::<usize>() {
                Ok(hole) if i % 2 == 1 => parts.push(self.holes[hole].clone()),
                _ if piece.is_empty() => {}
                _ => parts.push(quote!(#piece)),
            }
        }
        parts
    }
}

fn is_by_ref(name: &str) -> bool {
    matches!(name, "ByRef" | "ByRefMut")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(ty: &str) -> Result<String> {
        let mut names = Names::new(syn::parse_str("Own").unwrap(), "A");
        let ty = names.of(&syn::parse_str(ty).unwrap())?;
        let text = names.data.type_name(ty);
        // `{Path.}` stands for the two holes of a type
        let parts = names.parts(&text).into_iter().map(|part| {
            let part = part.to_string().replace(' ', "");
            match part.strip_prefix('<') {
                None => part.trim_matches('"').to_string(),
                Some(_) if part.ends_with("NAMESPACE") => "{".into(),
                Some(path) => {
                    let path = path.split("as::qmerge_rs").next().unwrap();
                    format!("{path}}}")
                }
            }
        });
        Ok(parts.collect::<String>().replace("{.", "{"))
    }

    #[test]
    fn names_types() {
        for (rust, expected) in [
            ("i32", "System.Int32"),
            ("usize", "System.UIntPtr"),
            ("Gc<a::Transform>", "{a::Transform}"),
            ("libil2cpp::Gc<Self>", "{Own}"),
            ("Gc<Il2CppArray<Gc<T>>>", "{T}[]"),
            ("ByRef<f32>", "System.Single&"),
            ("*const c_void", "System.Void*"),
            ("*mut Vector3", "{Vector3}*"),
            ("Gc<List_1<i32>>", "{List_1<i32>}<System.Int32>"),
            (
                "Map<Gc<A>, List<Gc<Self>>>",
                "{Map<Gc<A>,List<Gc<Own>>>}<{A},{List<Gc<Own>>}<{Own}>>",
            ),
        ] {
            assert_eq!(name(rust).unwrap(), expected);
        }
        for bad in ["&Transform", "[i32; 3]", "char", "fn()", "(i32, i32)"] {
            assert!(name(bad).is_err(), "{bad}");
        }
    }
}
