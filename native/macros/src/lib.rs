//! The `merge_type!` macro. `qmerge-rs` documents it and exports it.
//!
//! ```text
//!   source text ── syntax.rs ──> Block ── expand.rs ──> Rust code, and a
//!                                           │           description of the type
//!                                           │
//!                     names.rs: Rust types as C# type references
//!                     attribute.rs: C# attributes
//! ```

mod attribute;
mod expand;
mod names;
mod options;
mod syntax;

#[proc_macro]
pub fn merge_type(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
    let block = syn::parse_macro_input!(input as syntax::Block);
    expand::expand(block)
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
