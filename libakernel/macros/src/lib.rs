use proc_macro::TokenStream;
use proc_macro2::Span;
use syn::{Error, ItemFn, ItemTrait, parse_macro_input};

mod export;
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
pub fn export(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let tr = parse_macro_input!(item as ItemFn);
    export::expand(tr).into()
}
