//! The Rust code and the description of a declared type.

use crate::attribute;
use crate::names::{self, Names};
use crate::options::{self, Options, is_own};
use crate::syntax::{Base, Block, Field, Impl, Method};
use merge_data::{
    AddedField, AddedMethod, AddedParameter, AddedProperty, AddedTypeDefinition, CustomAttribute,
    IS_VALUE_TYPE, MethodDescription,
};
use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{Attribute, Error, FnArg, Ident, LitStr, Pat, Path, Result, ReturnType, Type};

const TYPE_ACCESS: u32 = 0x1;
const TYPE_SEQUENTIAL_LAYOUT: u32 = 0x8;
const TYPE_SEALED: u32 = 0x100;
const TYPE_BEFORE_FIELD_INIT: u32 = 0x10_0000;
const MEMBER_ACCESS: u32 = 0x7;
const PRIVATE: u32 = 0x1;
const PUBLIC: u32 = 0x6;
const STATIC: u32 = 0x10;
const FINAL: u32 = 0x20;
const VIRTUAL: u32 = 0x40;
const HIDE_BY_SIG: u32 = 0x80;
const NEW_SLOT: u32 = 0x100;
const SPECIAL_NAME: u32 = 0x800;
const RT_SPECIAL_NAME: u32 = 0x1000;

/// Whose methods an `impl` has.
#[derive(Clone)]
enum Origin {
    Export,
    /// Overrides those of the parent
    Parent(Base),
    Interface(Base),
}

/// A method's signature, checked.
struct Signature {
    ident: Ident,
    receiver: Option<syn::Receiver>,
    names: Vec<Ident>,
    types: Vec<Type>,
    /// What C# gets; `None` is `void`
    result: Option<Type>,
    /// Whether the body returns a `Result` of it
    fallible: bool,
}

struct Expander {
    ident: Ident,
    vis: syn::Visibility,
    is_class: bool,
    /// In front of the names of everything the library exports for the type
    prefix: String,
    names: Names,
    ty: AddedTypeDefinition,
    /// Items of the type's `impl`
    items: Vec<TokenStream>,
    trait_impls: Vec<TokenStream>,
    has_constructor: bool,
    static_constructor: Option<Method>,
}

fn unwrapped(attrs: &[Attribute]) -> impl Iterator<Item = &Attribute> {
    attrs.iter().filter(|a| !is_own(a))
}

/// Keep going after an error, to report all of them at once.
fn note(errors: &mut Option<Error>, result: Result<()>) {
    if let Err(error) = result {
        match errors {
            Some(errors) => errors.extend(error),
            None => *errors = Some(error),
        }
    }
}

/// ``Ns.Outer/IList`1`` and `ns::IList_1` are both `IList_1`.
fn last_name(base: &Base) -> String {
    match base {
        Base::Path(ty) => match &**ty {
            Type::Path(path) => match path.path.segments.last() {
                Some(segment) => segment.ident.unraw().to_string(),
                None => String::new(),
            },
            _ => String::new(),
        },
        Base::Name(name) => {
            let name = name.value();
            let name = name.split('<').next().unwrap_or_default();
            let last = name.rsplit(['.', '/']).next().unwrap_or_default();
            last.replace('`', "_")
        }
    }
}

fn without_arity(name: &str) -> &str {
    match name.rsplit_once('_') {
        Some((name, arity)) if !arity.is_empty() && arity.bytes().all(|b| b.is_ascii_digit()) => {
            name
        }
        _ => name,
    }
}

/// The one of `bases` that a trait is for, by their names.
fn base_of_trait(path: &Path, bases: &[Base]) -> Result<usize> {
    let name = match path.segments.last() {
        Some(segment) => segment.ident.unraw().to_string(),
        None => String::new(),
    };
    let name = name.strip_suffix("_Methods").unwrap_or(&name);
    if let Some(index) = bases.iter().position(|base| last_name(base) == name) {
        return Ok(index);
    }
    let same = |base: &Base| without_arity(&last_name(base)) == without_arity(name);
    let mut similar = (0..bases.len()).filter(|&i| same(&bases[i]));
    match (similar.next(), similar.next()) {
        (Some(index), None) => Ok(index),
        (None, _) => Err(Error::new_spanned(
            path,
            format!("neither the parent nor an interface of the type is called `{name}`"),
        )),
        _ => Err(Error::new_spanned(
            path,
            format!("several bases are called `{name}`: add the number of generic arguments"),
        )),
    }
}

impl Signature {
    fn new(sig: &syn::Signature) -> Result<Self> {
        let wrong = [
            (sig.unsafety.map(|t| t.span()), "unsafe"),
            (sig.asyncness.map(|t| t.span()), "async"),
            (sig.variadic.as_ref().map(|t| t.span()), "variadic"),
            (sig.generics.lt_token.map(|t| t.span()), "generic"),
        ];
        for (span, what) in wrong {
            if let Some(span) = span {
                return Err(Error::new(
                    span,
                    format!("C# cannot call a method that is {what}"),
                ));
            }
        }
        let mut names = Vec::new();
        let mut types = Vec::new();
        let mut receiver = None;
        for input in &sig.inputs {
            match input {
                FnArg::Receiver(r) => {
                    if r.colon_token.is_some() {
                        let message = "use `&self` or `&mut self`";
                        return Err(Error::new_spanned(r, message));
                    }
                    receiver = Some(r.clone());
                }
                FnArg::Typed(typed) => {
                    let Pat::Ident(pattern) = &*typed.pat else {
                        return Err(Error::new_spanned(&typed.pat, "expected a name"));
                    };
                    names.push(pattern.ident.clone());
                    types.push((*typed.ty).clone());
                }
            }
        }
        let result = match &sig.output {
            ReturnType::Default => None,
            ReturnType::Type(_, ty) => Some((**ty).clone()),
        };
        let inner = result.as_ref().and_then(names::result_of).cloned();
        let fallible = inner.is_some();
        let is_unit = |ty: &Type| matches!(ty, Type::Tuple(tuple) if tuple.elems.is_empty());
        Ok(Self {
            ident: sig.ident.clone(),
            receiver,
            names,
            types,
            result: inner.or(result).filter(|ty| !is_unit(ty)),
            fallible,
        })
    }

    fn result(&self) -> TokenStream {
        match &self.result {
            Some(ty) => quote!(#ty),
            None => quote!(()),
        }
    }
}

/// The fn with another name, and without the macro's attributes.
fn body(method: &Method, name: &Ident) -> TokenStream {
    let attrs = unwrapped(&method.attrs).filter(|a| !a.path().is_ident("doc"));
    let mut sig = method.sig.clone();
    sig.ident = name.clone();
    strip_parameters(&mut sig);
    let block = &method.body;
    quote!(#[doc(hidden)] #(#attrs)* #sig #block)
}

fn strip_parameters(sig: &mut syn::Signature) {
    for input in &mut sig.inputs {
        if let FnArg::Typed(typed) = input {
            typed.attrs.retain(|a| !is_own(a));
        }
    }
}

pub fn expand(block: Block) -> Result<TokenStream> {
    let mut options = Options::read(&block.attrs)?;
    let mut text = |key: &str| -> Result<Option<String>> {
        let positional = matches!(key, "assembly" | "namespace");
        let first = positional.then(|| options.take_first_text()).flatten();
        let text = first.or(options.take_text(key)?);
        Ok(text.map(|text| text.value()))
    };
    let assembly = text("assembly")?.unwrap_or_else(|| {
        let name = std::env::var("CARGO_PKG_NAME").unwrap_or_default();
        name.replace('-', "_")
    });
    let namespace = text("namespace")?.unwrap_or_default();
    let name = text("name")?.unwrap_or_else(|| block.ident.unraw().to_string());
    let runtime_namespace = options.take_type("runtime_namespace");
    let mut attributes = TYPE_ACCESS | TYPE_BEFORE_FIELD_INIT;
    if !block.is_class {
        attributes |= TYPE_SEQUENTIAL_LAYOUT | TYPE_SEALED;
    }
    let attributes = options.take_flags(options::TYPE_FLAGS, TYPE_ACCESS, attributes)?;
    options.finish()?;

    let exportable = |c: char| if c.is_ascii_alphanumeric() { c } else { '_' };
    let prefix: String = format!("__qmerge_{assembly}_{namespace}_{name}")
        .chars()
        .map(exportable)
        .collect();
    let mut names = Names::new(block.ident.clone(), &assembly);
    let custom_attributes = attribute::read_own(&block.attrs, &mut names)?;

    // A struct has no parent to choose
    let (parent, interfaces) = match block.is_class {
        true => (block.bases.first(), block.bases.get(1..).unwrap_or(&[])),
        false => (None, &block.bases[..]),
    };
    let parent_type = parent.map(|parent| names.of_base(parent)).transpose()?;
    let interface_types = interfaces.iter().map(|i| names.of_base(i));
    let interface_types = interface_types.collect::<Result<_>>()?;

    let mut expander = Expander {
        ty: AddedTypeDefinition {
            parent_type,
            interfaces: interface_types,
            flags: attributes,
            bitfield: match block.is_class {
                true => 0,
                false => IS_VALUE_TYPE,
            },
            hash_symbol: Some(format!("{prefix}__hash")),
            custom_attributes,
            ..names.data.new_type(&namespace, &name)
        },
        ident: block.ident.clone(),
        vis: block.vis.clone(),
        is_class: block.is_class,
        prefix,
        names,
        items: Vec::new(),
        trait_impls: Vec::new(),
        has_constructor: false,
        static_constructor: None,
    };

    let mut errors = None;
    let fields = Fields::sort(&block, parent, &mut expander, &mut errors);
    let mut implemented = vec![false; block.bases.len()];
    for item in &block.impls {
        note(
            &mut errors,
            (|| {
                let origin = match &item.of_trait {
                    None => Origin::Export,
                    Some(path) => {
                        let index = base_of_trait(path, &block.bases)?;
                        implemented[index] = true;
                        let base = block.bases[index].clone();
                        match index == 0 && block.is_class {
                            true => Origin::Parent(base),
                            false => Origin::Interface(base),
                        }
                    }
                };
                expander.implement(item, &origin, &fields)
            })(),
        );
    }
    let first_interface = usize::from(block.is_class);
    for (base, implemented) in block.bases.iter().zip(implemented).skip(first_interface) {
        if !implemented {
            let name = last_name(base);
            let span = match base {
                Base::Path(ty) => ty.span(),
                Base::Name(name) => name.span(),
            };
            let message = format!("there is no `trait impl {name} for {}`", block.ident);
            note(&mut errors, Err(Error::new(span, message)));
        }
    }
    if block.is_class && !expander.has_constructor {
        let default: Method = syn::parse_quote!(
            fn _ctor(&mut self) {}
        );
        note(&mut errors, expander.constructor(&default, &fields));
    } else if let Some(field) = fields.managed.iter().find(|f| f.default.is_some())
        && !expander.has_constructor
    {
        let message = "a struct with default values needs a `_ctor`, as C# can make one without";
        note(&mut errors, Err(Error::new(field.ident.span(), message)));
    }
    note(&mut errors, expander.static_constructor(&fields));
    if let Some(errors) = errors {
        return Err(errors);
    }

    let parent = parent.and_then(|parent| match parent {
        Base::Path(ty) => Some(&**ty),
        Base::Name(_) => None,
    });
    expander.properties(&block)?;
    let definition = expander.definition(&block, &fields, parent);
    let lifetime = expander.lifetime(&fields, parent);
    let identity = expander.identity(runtime_namespace)?;
    let upcasts = block.is_class.then(|| expander.upcasts(parent, interfaces));
    let description = expander.description(&fields, parent);
    let Expander {
        ident,
        items,
        trait_impls,
        names,
        ..
    } = expander;
    let checks = &names.checks;
    Ok(quote! {
        #definition
        #identity
        #upcasts
        #[allow(non_snake_case, clippy::too_many_arguments, clippy::not_unsafe_ptr_arg_deref)]
        #[allow(clippy::missing_safety_doc, improper_ctypes_definitions)]
        impl #ident {
            #lifetime
            #(#items)*
        }
        #(#trait_impls)*
        const _: () = {
            #[allow(dead_code)]
            fn check() { #(#checks)* }
            #description
        };
    })
}

struct Fields {
    managed: Vec<Field>,
    native: Vec<Field>,
    statics: Vec<Field>,
}

/// How a class stores a field that C# sees.
fn stored(field: &Field) -> TokenStream {
    let ty = &field.ty;
    match names::primitive(ty) {
        Some(_) => quote!(#ty),
        None => quote!(::qmerge_rs::Field<#ty>),
    }
}

impl Fields {
    fn sort(
        block: &Block,
        parent: Option<&Base>,
        expander: &mut Expander,
        errors: &mut Option<Error>,
    ) -> Self {
        let mut fields = Self {
            managed: Vec::new(),
            native: Vec::new(),
            statics: Vec::new(),
        };
        for field in &block.fields {
            let field = Field {
                attrs: field.attrs.clone(),
                vis: field.vis.clone(),
                is_static: field.is_static,
                ident: field.ident.clone(),
                // Not only the struct uses it, where it would mean the same
                ty: match expander.names.without_self(&field.ty) {
                    Ok(ty) => ty,
                    Err(error) => {
                        note(errors, Err(error));
                        continue;
                    }
                },
                default: field.default.clone(),
            };
            let result = fields.add(field, parent, expander);
            note(errors, result);
        }
        fields
    }

    fn add(&mut self, field: Field, parent: Option<&Base>, expander: &mut Expander) -> Result<()> {
        let error = |message: &str| Err(Error::new(field.ident.span(), message));
        let mut options = Options::read(&field.attrs)?;
        if !field.is_static && matches!(parent, Some(Base::Name(_))) {
            return error(
                "a class with fields needs its parent as a path: Rust has to know how large it is",
            );
        }
        if options.take_word("native").is_some() {
            options.finish()?;
            if field.is_static || !expander.is_class {
                return error("only a field of an object can be native");
            }
            self.native.push(field);
            return Ok(());
        }
        if !field.is_static && !self.native.is_empty() {
            return error("C# fields must come before `#[merge(native)]` fields");
        }
        let name = options.take_text("name")?;
        let ty = match options.take_type("type") {
            Some(ty) => expander.names.of_base(&ty)?,
            None => expander.names.of_value(&field.ty)?,
        };
        let mut attributes = options.take_flags(options::FIELD_FLAGS, MEMBER_ACCESS, PUBLIC)?;
        options.finish()?;
        if field.is_static {
            attributes |= STATIC;
        }
        let name = name.map_or_else(|| field.ident.unraw().to_string(), |name| name.value());
        expander.ty.fields.push(AddedField {
            name: name.clone(),
            ty: expander.names.data.with_attrs(ty, attributes as u16),
            token: 0,
            default_val: None,
            custom_attributes: attribute::read_own(&field.attrs, &mut expander.names)?,
        });
        if field.is_static {
            expander.static_accessors(&field, &name);
            self.statics.push(field);
        } else {
            self.managed.push(field);
        }
        Ok(())
    }
}

impl Expander {
    /// A method that takes and returns nothing.
    fn entry(
        &mut self,
        name: &str,
        flags: u32,
        symbol: &str,
        custom_attributes: Vec<CustomAttribute>,
    ) -> AddedMethod {
        let declaring_type = self.names.data.definition_of(self.ty.byval_type);
        AddedMethod {
            name: name.into(),
            declaring_type: declaring_type.expect("a declared type is a class or struct"),
            return_ty: self.names.data.parse_type("void"),
            parameters: Vec::new(),
            generic_container: None,
            token: 0,
            flags: flags as u16,
            iflags: 0,
            slot: u16::MAX,
            symbol: Some(symbol.into()),
            overrides: None,
            custom_attributes,
        }
    }

    /// The method of `defining_type` with the same signature.
    fn describe(&mut self, defining_type: usize, name: &str, method: &AddedMethod) -> usize {
        self.names.data.add_method(MethodDescription {
            defining_type,
            name: name.into(),
            params: method.parameters.iter().map(|p| p.ty).collect(),
            return_ty: method.return_ty,
            num_gen_params: 0,
        })
    }

    /// `Panel::count()` and `Panel::set_count(value)`
    fn static_accessors(&mut self, field: &Field, name: &str) {
        let Field { ident, vis, ty, .. } = field;
        let setter = format_ident!("set_{}", ident.unraw());
        let address = format_ident!("__qmerge_address_of_{}", ident.unraw());
        let attrs = unwrapped(&field.attrs);
        self.items.push(quote! {
            #[doc(hidden)]
            fn #address() -> *mut #ty {
                static ADDRESS: ::std::sync::OnceLock<usize> = ::std::sync::OnceLock::new();
                let class = <Self as ::qmerge_rs::libil2cpp::Type>::class();
                ::qmerge_rs::__private::static_field(&ADDRESS, class, #name).cast()
            }
            #(#attrs)*
            #vis fn #ident() -> #ty {
                // SAFETY: il2cpp keeps a value of this type there.
                unsafe { Self::#address().read() }
            }
            #vis fn #setter(value: #ty) {
                // SAFETY: as above.
                unsafe { ::qmerge_rs::__private::store(Self::#address(), value) }
            }
        });
    }

    fn implement(&mut self, item: &Impl, origin: &Origin, fields: &Fields) -> Result<()> {
        let mut errors = None;
        let mut trait_items = Vec::new();
        for method in &item.methods {
            let result = match (origin, method.sig.ident.to_string().as_str()) {
                (Origin::Export, "_cctor") => {
                    if !method.sig.inputs.is_empty() || method.base.is_some() {
                        let message = "a static constructor has no parameters";
                        Err(Error::new_spanned(&method.sig, message))
                    } else {
                        self.static_constructor = Some(Method {
                            attrs: method.attrs.clone(),
                            vis: method.vis.clone(),
                            is_virtual: false,
                            sig: method.sig.clone(),
                            base: None,
                            body: method.body.clone(),
                        });
                        Ok(())
                    }
                }
                (Origin::Export, name) if name == "_ctor" || is_constructor(method) => {
                    self.constructor(method, fields)
                }
                _ => match self.method(method, item, origin) {
                    Ok(items) => {
                        trait_items.push(items);
                        Ok(())
                    }
                    Err(error) => Err(error),
                },
            };
            note(&mut errors, result);
        }
        if let Some(errors) = errors {
            return Err(errors);
        }
        if let Some(path) = &item.of_trait {
            let ident = &self.ident;
            let attrs = &item.attrs;
            self.trait_impls.push(quote! {
                #(#attrs)*
                impl #path for #ident { #(#trait_items)* }
            });
        }
        Ok(())
    }

    fn parameters(&mut self, method: &Method) -> Result<Vec<AddedParameter>> {
        let typed = method.sig.inputs.iter().filter_map(|input| match input {
            FnArg::Typed(typed) => Some(typed),
            FnArg::Receiver(_) => None,
        });
        let mut parameters = Vec::new();
        for parameter in typed {
            let mut options = Options::read(&parameter.attrs)?;
            let ty = match options.take_type("type") {
                Some(ty) => self.names.of_base(&ty)?,
                None => self.names.of_value(&parameter.ty)?,
            };
            options.finish()?;
            let name = match &*parameter.pat {
                Pat::Ident(pattern) => pattern.ident.unraw().to_string(),
                _ => String::new(),
            };
            parameters.push(AddedParameter {
                name,
                token: 0,
                ty,
                default_val: None,
                custom_attributes: attribute::read_own(&parameter.attrs, &mut self.names)?,
            });
        }
        Ok(parameters)
    }

    /// What il2cpp calls. `body` is an expression of type `Result<T>`, and has
    /// `__this`, a `*mut c_void`, and the parameters.
    fn shim(&mut self, symbol: &str, signature: &Signature, has_this: bool, body: TokenStream) {
        let Signature { names, types, .. } = signature;
        let result = signature.result();
        let ident = Ident::new(symbol, Span::call_site());
        let this = has_this.then(|| quote!(__this: *mut ::core::ffi::c_void,));
        self.items.push(quote! {
            #[doc(hidden)]
            #[unsafe(no_mangle)]
            pub unsafe extern "C-unwind" fn #ident(#this #(#names: #types),*) -> #result {
                // SAFETY: il2cpp calls this with what the manifest says.
                unsafe { ::qmerge_rs::__private::run(move || #body) }
            }
        });
    }

    /// For a method of a trait, returns what goes into its `impl`.
    fn method(&mut self, method: &Method, item: &Impl, origin: &Origin) -> Result<TokenStream> {
        let signature = Signature::new(&method.sig)?;
        let error = |message: &str| Err(Error::new(signature.ident.span(), message));
        if let Some((span, _)) = &method.base {
            return Err(Error::new(*span, "only a constructor has a `base(..)`"));
        }
        let mut options = Options::read(&method.attrs)?;
        let rust_name = signature.ident.unraw().to_string();
        let name = match options.take_text("name")? {
            Some(name) => name.value(),
            None => rust_name.clone(),
        };
        if name == "Finalize" && signature.names.is_empty() && self.is_class {
            return error(&format!(
                "write `impl Drop for {}` outside of the block: `Finalize` calls it",
                self.ident
            ));
        }
        let mut overrides = match options.take_text("overrides")? {
            Some(text) => {
                let value = text.value();
                let Some((ty, name)) = value.rsplit_once("::") else {
                    return Err(Error::new(text.span(), "expected `Namespace.Type::Method`"));
                };
                Some((self.names.data.parse_type(ty), name.to_owned()))
            }
            None => None,
        };
        let mut flags = PUBLIC | HIDE_BY_SIG;
        match origin {
            Origin::Export if overrides.is_some() => flags |= VIRTUAL,
            Origin::Export if method.is_virtual => flags |= VIRTUAL | NEW_SLOT,
            Origin::Export => {}
            Origin::Parent(base) => {
                flags |= VIRTUAL;
                let base = self.names.of_base(base)?;
                overrides.get_or_insert((base, name.clone()));
            }
            Origin::Interface(base) => {
                flags |= VIRTUAL | FINAL | NEW_SLOT;
                let base = self.names.of_base(base)?;
                overrides.get_or_insert((base, name.clone()));
            }
        }
        let is_virtual = flags & VIRTUAL != 0;
        if signature.receiver.is_none() {
            flags |= STATIC;
            if is_virtual {
                return error("a virtual method needs a `self`");
            }
        }
        let property = accessor(&name, &signature);
        if property.is_some() {
            flags |= SPECIAL_NAME;
        }
        let flags = options.take_flags(options::METHOD_FLAGS, MEMBER_ACCESS, flags)?;
        options.finish()?;

        // The receiver
        let receive = match &signature.receiver {
            None => None,
            Some(r) if r.reference.is_none() => {
                if self.is_class {
                    let message = "C# owns the object: use `&self` or `&mut self`";
                    return Err(Error::new_spanned(r, message));
                }
                Some(quote!(__this.cast::<Self>().read(),))
            }
            Some(r) if r.mutability.is_some() => Some(quote!(&mut *__this.cast::<Self>(),)),
            Some(_) => Some(quote!(&*__this.cast::<Self>(),)),
        };

        let parameters = self.parameters(method)?;
        let index = self.ty.methods.len();
        let unique = match &item.of_trait {
            Some(path) => match path.segments.last() {
                Some(segment) => format!("{}_{rust_name}", segment.ident),
                None => rust_name.clone(),
            },
            None => rust_name.clone(),
        };
        let symbol = format!("{}_{unique}", self.prefix);
        let return_type = self.names.of_result(signature.result.as_ref())?;
        let attributes = attribute::read(&method.attrs, &mut self.names)?;
        if !attributes.of_property.is_empty() && property.is_none() {
            return error("`property:` is only for `get_X() -> T` and `set_X(value: T)`");
        }
        let mut entry = self.entry(&name, flags, &symbol, attributes.own);
        entry.return_ty = return_type;
        entry.parameters = parameters;
        if let Some((base, name)) = overrides {
            let Some(base) = self.names.data.definition_of(base) else {
                return error("only a method of a class or interface can be overridden");
            };
            entry.overrides = Some(self.describe(base, &name, &entry));
        }
        self.ty.methods.push(entry);

        // A virtual call has to go through il2cpp, so the body gets another
        // name. A struct has nothing that could override it.
        let hidden = (is_virtual && self.is_class) || item.of_trait.is_some();
        let called = match hidden {
            true => format_ident!("__qmerge_body_{unique}"),
            false => signature.ident.clone(),
        };
        let arguments = &signature.names;
        let prepare =
            (self.is_class && receive.is_some()).then(|| quote!(Self::__qmerge_prepare(__this);));
        let call = quote_spanned!(signature.ident.span()=> Self::#called(#receive #(#arguments),*));
        let call = match signature.fallible {
            true => call,
            false => quote!(::core::result::Result::Ok(#call)),
        };
        let has_this = signature.receiver.is_some();
        self.shim(&symbol, &signature, has_this, quote!({ #prepare #call }));

        let docs = unwrapped(&method.attrs).collect::<Vec<_>>();
        let mut sig = method.sig.clone();
        strip_parameters(&mut sig);
        let vis = &method.vis;
        let block = &method.body;
        if !hidden {
            self.items.push(quote!(#(#docs)* #vis #sig #block));
            return Ok(TokenStream::new());
        }
        self.items.push(body(method, &called));
        let docs = docs.into_iter().filter(|a| a.path().is_ident("doc"));
        let result = signature.result();
        let value = quote!(::qmerge_rs::libil2cpp::Result<#result>);
        let through = |function: &str| {
            let function = Ident::new(function, Span::call_site());
            quote! {
                // SAFETY: the types are those of the method.
                unsafe {
                    ::qmerge_rs::__private::#function(
                        <Self as ::qmerge_rs::libil2cpp::Type>::class(),
                        #index,
                        #name,
                        ::core::ptr::from_ref(self).cast_mut().cast(),
                        (#(#arguments,)*),
                    )
                }
            }
        };
        if self.is_class
            && matches!(origin, Origin::Export | Origin::Parent(_))
            && flags & NEW_SLOT == 0
        {
            let mut sig = sig.clone();
            sig.ident = format_ident!("base_{rust_name}");
            sig.output = syn::parse_quote!(-> #value);
            let call = through("call_base");
            let doc = format!("The parent's `{name}`.");
            self.items
                .push(quote!(#[doc = #doc] #[allow(dead_code)] pub #sig { #call }));
        }
        let call = match self.is_class {
            true => through("call_virtual"),
            false => {
                let this = signature.receiver.as_ref().map(|_| quote!(self,));
                let call = quote!(Self::#called(#this #(#arguments),*));
                match signature.fallible {
                    true => call,
                    false => quote!(::core::result::Result::Ok(#call)),
                }
            }
        };
        Ok(match (&item.of_trait, signature.fallible) {
            (None, _) => {
                sig.output = syn::parse_quote!(-> #value);
                self.items.push(quote!(#(#docs)* #vis #sig { #call }));
                TokenStream::new()
            }
            (Some(_), true) => quote!(#(#docs)* #sig { #call }),
            (Some(_), false) => quote! {
                #(#docs)*
                #sig {
                    let result: #value = #call;
                    ::qmerge_rs::__private::expect(result, #name)
                }
            },
        })
    }

    fn constructor(&mut self, method: &Method, fields: &Fields) -> Result<()> {
        let signature = Signature::new(&method.sig)?;
        let mut options = Options::read(&method.attrs)?;
        options.take_word("constructor");
        let flags = PUBLIC | HIDE_BY_SIG | SPECIAL_NAME | RT_SPECIAL_NAME;
        let flags = options.take_flags(options::METHOD_FLAGS, MEMBER_ACCESS, flags)?;
        options.finish()?;
        let is_mutable = |r: &syn::Receiver| r.reference.is_some() && r.mutability.is_some();
        if !signature.receiver.as_ref().is_some_and(is_mutable) || signature.result.is_some() {
            let message = "a constructor takes `&mut self`, and returns nothing";
            return Err(Error::new_spanned(&method.sig, message));
        }
        let has_parent = self.ty.parent_type.is_some();
        if let Some((span, arguments)) = &method.base
            && !has_parent
            && !arguments.is_empty()
        {
            return Err(Error::new(*span, "there is no parent to take arguments"));
        }
        let rust_name = signature.ident.unraw().to_string();
        let symbol = format!("{}_{rust_name}", self.prefix);
        let parameters = self.parameters(method)?;
        let attributes = attribute::read_own(&method.attrs, &mut self.names)?;
        let mut entry = self.entry(".ctor", flags, &symbol, attributes);
        entry.parameters = parameters;
        self.ty.methods.push(entry);
        self.has_constructor = true;

        let body_name = format_ident!("__qmerge_body_{rust_name}");
        self.items.push(body(method, &body_name));
        let defaults = fields.managed.iter().filter_map(|field| {
            let (ident, ty) = (&field.ident, &field.ty);
            let default = field.default.as_ref()?;
            let is_plain = !self.is_class || names::primitive(ty).is_some();
            Some(match is_plain {
                true => quote!(__object.#ident = #default;),
                false => quote!(__object.#ident.set(#default);),
            })
        });
        let base = has_parent.then(|| {
            let arguments = method.base.iter().flat_map(|(_, arguments)| arguments);
            quote! {
                ::qmerge_rs::__private::base_constructor(
                    <Self as ::qmerge_rs::libil2cpp::Type>::class(),
                    __this,
                    (#(#arguments,)*),
                )?;
            }
        });
        let prepare = self
            .is_class
            .then(|| quote!(Self::__qmerge_prepare(__this);));
        let Signature { names, types, .. } = &signature;
        let call = quote!(Self::#body_name(&mut *__this.cast::<Self>(), #(#names),*));
        let call = match signature.fallible {
            true => call,
            false => quote!({ #call; ::core::result::Result::Ok(()) }),
        };
        let construct = format_ident!("__qmerge_construct_{rust_name}");
        self.items.push(quote! {
            #[doc(hidden)]
            unsafe fn #construct(
                __this: *mut ::core::ffi::c_void,
                #(#names: #types),*
            ) -> ::qmerge_rs::libil2cpp::Result<()> {
                // SAFETY: the caller has a new object of this type.
                unsafe {
                    #prepare
                    {
                        #[allow(unused_variables)]
                        let __object = &mut *__this.cast::<Self>();
                        #(#defaults)*
                    }
                    #base
                    #call
                }
            }
        });
        self.shim(
            &symbol,
            &signature,
            true,
            quote!(Self::#construct(__this, #(#names),*)),
        );

        let new = match rust_name.as_str() {
            "_ctor" => format_ident!("New"),
            name => format_ident!("New_{name}"),
        };
        let vis = &self.vis;
        let docs = unwrapped(&method.attrs).filter(|a| a.path().is_ident("doc"));
        self.items.push(match self.is_class {
            true => quote! {
                #(#docs)*
                #[allow(dead_code)]
                #vis fn #new(
                    #(#names: #types),*
                ) -> ::qmerge_rs::libil2cpp::Result<::qmerge_rs::libil2cpp::Gc<Self>> {
                    let class = <Self as ::qmerge_rs::libil2cpp::Type>::class();
                    let object = class.instantiate::<Self>();
                    // SAFETY: it is new.
                    unsafe { Self::#construct(::core::ptr::from_mut(object).cast(), #(#names),*)? };
                    ::core::result::Result::Ok(object.into())
                }
            },
            false => quote! {
                #(#docs)*
                #[allow(dead_code)]
                #vis fn #new(#(#names: #types),*) -> ::qmerge_rs::libil2cpp::Result<Self> {
                    // SAFETY: C# makes values of zeros too.
                    unsafe {
                        let mut value = ::core::mem::zeroed::<Self>();
                        Self::#construct((&raw mut value).cast(), #(#names),*)?;
                        ::core::result::Result::Ok(value)
                    }
                }
            },
        });
        Ok(())
    }

    fn static_constructor(&mut self, fields: &Fields) -> Result<()> {
        let written = self.static_constructor.take();
        let defaults: Vec<_> = fields
            .statics
            .iter()
            .filter_map(|field| {
                let set = format_ident!("set_{}", field.ident.unraw());
                let default = field.default.as_ref()?;
                Some(quote!(Self::#set(#default);))
            })
            .collect();
        if written.is_none() && defaults.is_empty() {
            return Ok(());
        }
        let method = written.unwrap_or_else(|| {
            syn::parse_quote!(
                fn _cctor() {}
            )
        });
        let signature = Signature::new(&method.sig)?;
        if signature.result.is_some() {
            let message = "a static constructor returns nothing";
            return Err(Error::new_spanned(&method.sig.output, message));
        }
        Options::read(&method.attrs)?.finish()?;
        let symbol = format!("{}__cctor", self.prefix);
        let flags = PRIVATE | STATIC | HIDE_BY_SIG | SPECIAL_NAME | RT_SPECIAL_NAME;
        let attributes = attribute::read_own(&method.attrs, &mut self.names)?;
        let entry = self.entry(".cctor", flags, &symbol, attributes);
        self.ty.methods.push(entry);
        let name = format_ident!("__qmerge_body__cctor");
        self.items.push(body(&method, &name));
        let call = match signature.fallible {
            true => quote!(Self::#name()),
            false => quote!({ Self::#name(); ::core::result::Result::Ok(()) }),
        };
        self.shim(&symbol, &signature, false, quote!({ #(#defaults)* #call }));
        Ok(())
    }

    /// `get_X` and `set_X` make the property `X`.
    fn properties(&mut self, block: &Block) -> Result<()> {
        let methods = block.impls.iter().flat_map(|item| &item.methods);
        for method in methods {
            let mut options = Options::read(&method.attrs)?;
            let name = match options.take_text("name")? {
                Some(name) => name.value(),
                None => method.sig.ident.unraw().to_string(),
            };
            let Some((property, is_getter)) = accessor(&name, &Signature::new(&method.sig)?) else {
                continue;
            };
            let attributes = attribute::read(&method.attrs, &mut self.names)?.of_property;
            let own = self
                .ty
                .methods
                .iter()
                .find(|m| m.name == name && m.parameters.len() == usize::from(!is_getter));
            let own = own.expect("the methods come first").clone();
            let own = self.describe(own.declaring_type, &name, &own);
            let properties = &mut self.ty.properties;
            let index = match properties.iter().position(|p| p.name == property) {
                Some(index) => index,
                None => {
                    properties.push(AddedProperty {
                        name: property.into(),
                        get: None,
                        set: None,
                        attrs: 0,
                        token: 0,
                        custom_attributes: Vec::new(),
                    });
                    properties.len() - 1
                }
            };
            let entry = &mut properties[index];
            let slot = match is_getter {
                true => &mut entry.get,
                false => &mut entry.set,
            };
            if slot.replace(own).is_some() {
                let message = format!("there are two methods called `{name}`");
                return Err(Error::new(method.sig.ident.span(), message));
            }
            entry.custom_attributes.extend(attributes);
        }
        Ok(())
    }

    fn definition(&self, block: &Block, fields: &Fields, parent: Option<&Type>) -> TokenStream {
        let Self { ident, vis, .. } = self;
        let attrs = unwrapped(&block.attrs);
        let managed = fields.managed.iter().map(|field| {
            let Field { ident, vis, .. } = field;
            let attrs = unwrapped(&field.attrs);
            let ty = match self.is_class {
                true => stored(field),
                false => {
                    let ty = &field.ty;
                    quote!(#ty)
                }
            };
            quote!(#(#attrs)* #vis #ident: #ty)
        });
        let native = fields.native.iter().map(|field| {
            let Field { ident, vis, ty, .. } = field;
            let attrs = unwrapped(&field.attrs);
            quote!(#(#attrs)* #vis #ident: #ty)
        });
        let ready =
            (!fields.native.is_empty()).then(|| quote!(#[doc(hidden)] __qmerge_ready: bool,));
        let header = self.is_class.then(|| {
            let header = header(parent);
            quote!(#[doc(hidden)] __qmerge_parent: #header,)
        });
        quote! {
            #(#attrs)*
            #[repr(C)]
            #[allow(non_snake_case)]
            #vis struct #ident {
                #header
                #(#managed,)*
                #(#native,)*
                #ready
            }
        }
    }

    /// Setting up the native fields, and the finalizer.
    fn lifetime(&mut self, fields: &Fields, parent: Option<&Type>) -> TokenStream {
        if !self.is_class {
            return TokenStream::new();
        }
        let prepare_parent = parent.map(|parent| {
            quote! {
                {
                    // Does nothing unless the parent is a declared type too
                    #[allow(unused_imports)]
                    use ::qmerge_rs::__private::NotDeclared as _;
                    <#parent>::__qmerge_prepare(this);
                }
            }
        });
        let names: Vec<_> = fields.native.iter().map(|field| &field.ident).collect();
        let defaults = fields.native.iter().map(|field| match &field.default {
            Some(default) => quote!(#default),
            None => quote_spanned!(field.ty.span()=> ::core::default::Default::default()),
        });
        let set_up = (!names.is_empty()).then(|| {
            quote! {
                let object = this.cast::<Self>();
                if !(*object).__qmerge_ready {
                    #((&raw mut (*object).#names).write(#defaults);)*
                    (*object).__qmerge_ready = true;
                }
            }
        });
        let done = (!names.is_empty()).then(|| {
            // It is used again if its finalizer stored it somewhere
            quote!((*this.cast::<Self>()).__qmerge_ready = false;)
        });
        let finalize = Ident::new(&format!("{}_Finalize", self.prefix), Span::call_site());
        quote! {
            /// il2cpp makes an object of zeros, which are no valid native
            /// fields. If its constructor has not run, they are set here.
            #[doc(hidden)]
            pub unsafe fn __qmerge_prepare(this: *mut ::core::ffi::c_void) {
                // SAFETY: the caller has an object of this type.
                unsafe {
                    #prepare_parent
                    #set_up
                    let _ = this;
                }
            }
            #[doc(hidden)]
            #[unsafe(no_mangle)]
            pub unsafe extern "C-unwind" fn #finalize(this: *mut ::core::ffi::c_void) {
                // SAFETY: il2cpp calls it for an object that nothing uses.
                unsafe {
                    ::qmerge_rs::__private::run(move || {
                        Self::__qmerge_prepare(this);
                        ::core::ptr::drop_in_place(this.cast::<Self>());
                        #done
                        let class = <Self as ::qmerge_rs::libil2cpp::Type>::class();
                        ::qmerge_rs::__private::finalize_parent(class, this);
                        ::core::result::Result::Ok(())
                    })
                }
            }
        }
    }

    fn identity(&self, runtime_namespace: Option<Base>) -> Result<TokenStream> {
        let Self { ident, ty, .. } = self;
        let (namespace, name) = (&ty.namespace, &ty.name);
        let runtime_namespace = match runtime_namespace {
            None => quote!(#namespace),
            Some(Base::Path(path)) => quote!(::core::convert::AsRef::<str>::as_ref(&#path())),
            Some(Base::Name(name)) => {
                return Err(Error::new(name.span(), "expected the path of a function"));
            }
        };
        let implement = match self.is_class {
            true => quote!(unsafe_impl_reference_type),
            false => quote!(unsafe_impl_value_type),
        };
        let namespace = LitStr::new(namespace, Span::call_site());
        let name = LitStr::new(name, Span::call_site());
        let missing = format!(
            "the class {}.{} is missing: is qmerge installed, and is the type in the manifest \
             that is next to the mod's library?",
            ty.namespace, ty.name
        );
        Ok(quote! {
            impl #ident {
                pub const MERGE_NAMESPACE: &'static str = #namespace;
                pub const MERGE_NAME: &'static str = #name;

                /// The class in C#, or `None` if qmerge has not created it.
                pub fn merge_class() -> ::core::option::Option<
                    &'static ::qmerge_rs::libil2cpp::Il2CppClass,
                > {
                    static CLASS: ::std::sync::OnceLock<
                        &'static ::qmerge_rs::libil2cpp::Il2CppClass,
                    > = ::std::sync::OnceLock::new();
                    if let ::core::option::Option::Some(class) = CLASS.get() {
                        return ::core::option::Option::Some(class);
                    }
                    let class =
                        ::qmerge_rs::libil2cpp::Il2CppClass::find(#runtime_namespace, #name)?;
                    ::core::option::Option::Some(CLASS.get_or_init(|| class))
                }
            }
            ::qmerge_rs::libil2cpp::#implement!(
                in ::qmerge_rs::libil2cpp for #ident => #namespace.#name {
                    <#ident>::merge_class().expect(#missing)
                }
            );
        })
    }

    fn upcasts(&self, parent: Option<&Type>, interfaces: &[Base]) -> TokenStream {
        let ident = &self.ident;
        let deref = parent.map(|parent| {
            quote! {
                impl ::core::ops::Deref for #ident {
                    type Target = #parent;
                    fn deref(&self) -> &#parent { &self.__qmerge_parent }
                }
                impl ::core::ops::DerefMut for #ident {
                    fn deref_mut(&mut self) -> &mut #parent { &mut self.__qmerge_parent }
                }
            }
        });
        let interfaces = interfaces.iter().filter_map(|interface| match interface {
            Base::Path(ty) => Some(quote!(#ty)),
            Base::Name(_) => None,
        });
        let is_object = |ty: &Type| last_name(&Base::Path(Box::new(ty.clone()))) == "Il2CppObject";
        let own_parent = parent.filter(|ty| !is_object(ty)).map(|ty| quote!(#ty));
        let object = quote!(::qmerge_rs::libil2cpp::Il2CppObject);
        let casts = own_parent.into_iter().chain([object]).chain(interfaces);
        let casts = casts.map(|to| {
            quote! {
                impl ::core::convert::AsRef<#to> for #ident {
                    fn as_ref(&self) -> &#to {
                        // SAFETY: an object starts with its parent, which starts
                        // with the header. That is all an interface has.
                        unsafe { &*::core::ptr::from_ref(self).cast() }
                    }
                }
                impl ::core::convert::AsMut<#to> for #ident {
                    fn as_mut(&mut self) -> &mut #to {
                        // SAFETY: as above.
                        unsafe { &mut *::core::ptr::from_mut(self).cast() }
                    }
                }
            }
        });
        let casts = casts.collect::<Vec<_>>();
        quote!(#deref #(#casts)*)
    }

    /// What `qmerge-gen` reads from the library: a line of JSON. The compiler
    /// puts it together, as only it knows the names and sizes.
    fn description(&self, fields: &Fields, parent: Option<&Type>) -> TokenStream {
        let ident = &self.ident;
        let start = r#"{"qmerge":2,"native_size":"#;
        let mut data = self.names.data.clone();
        data.added_type_defintions.push(self.ty.clone());
        let data = serde_json::to_string(&data).expect("the data is valid JSON");
        let end = format!(r#","data":{data}}}"#);
        let parts = self.names.parts(&end);

        let native_size = match fields.native.is_empty() {
            true => quote!(0),
            false => {
                let managed = fields.managed.iter().map(stored);
                let header = header(parent);
                quote!({
                    #[repr(C)]
                    struct Managed(#header, #(#managed),*);
                    ::core::mem::size_of::<#ident>() - ::core::mem::size_of::<Managed>()
                })
            }
        };
        let drop = match self.is_class {
            true => quote!(::core::mem::needs_drop::<#ident>()),
            false => quote!({
                ::core::assert!(
                    !::core::mem::needs_drop::<#ident>(),
                    "C# copies structs, and never drops them"
                );
                false
            }),
        };
        let info = format_ident!("{}__info", self.prefix);
        let hash = format_ident!("{}__hash", self.prefix);
        quote! {
            const NATIVE_SIZE: [u8; 10] = ::qmerge_rs::__private::decimal(#native_size);
            const PARTS: &[&str] = &[
                #start,
                ::qmerge_rs::__private::text(&NATIVE_SIZE),
                r#","drop":"#,
                if #drop { "true" } else { "false" },
                #(#parts),*
            ];
            #[unsafe(no_mangle)]
            #[unsafe(link_section = ".qmerge")]
            #[allow(non_upper_case_globals)]
            pub static #info: [u8; ::qmerge_rs::__private::length(PARTS) + 1] =
                ::qmerge_rs::__private::line(PARTS);
            /// The runtime compares it with the manifest's.
            #[unsafe(no_mangle)]
            #[allow(non_upper_case_globals)]
            pub static #hash: [u8; 17] = ::qmerge_rs::__private::hash(PARTS);
        }
    }
}

fn is_constructor(method: &Method) -> bool {
    let options = Options::read(&method.attrs);
    options.is_ok_and(|mut options| options.take_word("constructor").is_some())
}

/// The property that a method belongs to, and whether it reads it.
fn accessor<'a>(name: &'a str, signature: &Signature) -> Option<(&'a str, bool)> {
    let count = signature.names.len();
    match name.split_once('_')? {
        ("get", property) if count == 0 && signature.result.is_some() => Some((property, true)),
        ("set", property) if count == 1 && signature.result.is_none() => Some((property, false)),
        _ => None,
    }
}

/// What an object starts with.
fn header(parent: Option<&Type>) -> TokenStream {
    match parent {
        // Its own finalizer drops it
        Some(parent) => quote!(::core::mem::ManuallyDrop<#parent>),
        None => quote!(::qmerge_rs::libil2cpp::Il2CppObject),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn error(block: &str) -> String {
        let result = syn::parse_str::<Block>(block).and_then(expand);
        let errors = result.err().map(|error| error.into_iter());
        let messages = errors.into_iter().flatten().map(|e| e.to_string());
        messages.collect::<Vec<_>>().join("; ")
    }

    #[test]
    fn explains_what_is_wrong() {
        for (block, expected) in [
            ("class A { x: i32 }", ""),
            ("struct A { x: i32 }", ""),
            ("enum A {}", "expected `class` or `struct`"),
            ("class A<T> {}", "cannot be generic"),
            ("class A { x: &B }", "write `Gc<T>`"),
            ("class A { x: char }", "4 bytes in Rust"),
            (
                "class A { #[merge(native)] x: B, y: i32 }",
                "must come before",
            ),
            ("struct A { #[merge(native)] x: B }", "can be native"),
            ("class A : \"N.B\" { x: i32 }", "needs its parent as a path"),
            ("struct A { x: i32 = 1 }", "needs a `_ctor`"),
            (
                "#[merge(parent = \"B\")] class A;",
                "write the parent and the interfaces",
            ),
            (
                "#[merge(selaed)] class A;",
                "unknown option `selaed`: known are public",
            ),
            ("#[merge(\"A\", \"B\", \"C\")] class A;", "needs a key"),
            (
                "class A { #[merge(ty = \"B\")] x: i32 }",
                "write `type = ..`",
            ),
            ("class A : B, I;", "no `trait impl I for A`"),
            ("class A : B; trait impl C for A {}", "is called `C`"),
            (
                "class A; impl A {}",
                "expected `export impl` or `trait impl`",
            ),
            ("class A; export impl B {}", "expected `A`"),
            ("class A; export impl A { fn f<T>() {} }", "is generic"),
            ("class A; export impl A { async fn f() {} }", "is async"),
            (
                "class A; export impl A { virtual fn f() {} }",
                "needs a `self`",
            ),
            (
                "class A; export impl A { new fn f(&self) {} }",
                "`new` is not needed",
            ),
            (
                "class A; export impl A { fn f(self) {} }",
                "C# owns the object",
            ),
            (
                "class A; export impl A { fn f(&self) : base() {} }",
                "only a constructor",
            ),
            (
                "class A; export impl A { fn _ctor(&self) {} }",
                "takes `&mut self`",
            ),
            (
                "class A; export impl A { fn _ctor(&mut self) : base(1) {} }",
                "no parent",
            ),
            (
                "class A; export impl A { fn Finalize(&self) {} }",
                "write `impl Drop for A`",
            ),
            (
                "class A; export impl A { #[merge(overrides = \"B.F\")] fn f(&self) {} }",
                "expected `Namespace.Type::Method`",
            ),
            ("#[attribute(\"B\"(x = 1, 2))] class A;", "come before"),
            ("#[attribute(property: \"B\")] class A;", "belongs on"),
            // All of them, not only the first
            ("class A { x: &B, y: char }", "for a `ref`; a `char`"),
        ] {
            let error = error(block);
            let fits = match expected {
                "" => error.is_empty(),
                _ => error.contains(expected),
            };
            assert!(fits, "{block}: {error:?}");
        }
    }

    #[test]
    fn finds_the_base_of_a_trait() {
        let bases = ["\"N.IList`1<int32>\"", "a::IList", "IMap_2<A, B>"];
        let bases = bases.map(|base| syn::parse_str(base).unwrap());
        let find = |path| base_of_trait(&syn::parse_str(path).unwrap(), &bases);
        assert_eq!(find("b::IList_1_Methods<i32>").unwrap(), 0);
        assert_eq!(find("IList").unwrap(), 1);
        assert_eq!(find("IMap").unwrap(), 2);
        assert!(find("IList_3").is_err());
        assert!(find("ISet").is_err());
    }
}
