use proc_macro::TokenStream;
use proc_macro2::Span;
use syn::{Error, ItemTrait, parse_macro_input};

mod export_mod;
mod import;
pub(crate) mod misc;
mod vtable;

#[proc_macro_attribute]
/// This macro was AI generated and is currently a proof of concept
pub fn vtable(attr: TokenStream, item: TokenStream) -> TokenStream {
    if !attr.is_empty() {
        return Error::new(Span::call_site(), "#[vtable] takes no arguments")
            .into_compile_error()
            .into();
    }
    let tr = parse_macro_input!(item as ItemTrait);
    vtable::expand(&tr)
        .unwrap_or_else(Error::into_compile_error)
        .into()
}

#[proc_macro_attribute]
/// Exports a given function to other modules.
///
/// if the function had an `extern "ABi"` no modifications would be done and it will only be exported,
/// otherwise we will generate an extern "C" version that will translate all the arguments into FFI safe type.
///
/// also works on statics although no hidden types are ever generated for statics.
///
/// syntax:
/// - `#[export]` fn|static
/// - `#[export("export_name")]` fn|static
pub fn export(attr: TokenStream, item: TokenStream) -> TokenStream {
    let export_name = parse_macro_input!(attr as Option<syn::LitStr>);
    let tr = parse_macro_input!(item as syn::Item);
    match tr {
        syn::Item::Fn(f) => export_mod::expand_fn(export_name.map(|n| n.value()), f).into(),
        syn::Item::Static(s) => export_mod::expand_static(export_name.map(|n| n.value()), s).into(),
        _ => syn::Error::new(
            Span::call_site(),
            "#[export] can only export static or function",
        )
        .into_compile_error()
        .into(),
    }
}

#[proc_macro_attribute]
/// Imports a given forgein function from other modules, opposite of [`export`].
///
/// syntax:
/// - `#[import]` fn
/// - `#[import("export_name")]` fn
///
/// NOTE: Usage of this macro is unsafe!, the given function signature and export_name must exactly match the [`export`] equavilent.
pub fn import(attr: TokenStream, item: TokenStream) -> TokenStream {
    let export_name = parse_macro_input!(attr as Option<syn::LitStr>);
    let tr = parse_macro_input!(item as syn::ForeignItem);
    match tr {
        syn::ForeignItem::Fn(f) => import::expand_fn(export_name.map(|n| n.value()), f).into(),
        _ => syn::Error::new(
            Span::call_site(),
            "#[import] can only import forgein function",
        )
        .into_compile_error()
        .into(),
    }
}
