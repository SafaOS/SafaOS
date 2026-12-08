use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::ForeignItemFn;

pub fn expand_fn(export_name: Option<String>, func: ForeignItemFn) -> TokenStream {
    let name = &func.sig.ident;
    let attrs = &func.attrs;
    let safety = &func.sig.safety;
    let is_async = func.sig.asyncness.is_some();
    let asyncness = (&func.sig.asyncness).iter();

    let vis = &func.vis;

    let inputs = &func.sig.inputs;
    let output = &func.sig.output;

    let export_name = export_name.unwrap_or_else(|| name.to_string());

    let ffi_name = format_ident!("ffi_{name}");
    let export_ident = format_ident!("exported_{name}");

    let ffi_sig = match crate::misc::sig_to_ffi_sig(&func.sig) {
        Ok(o) => o,
        Err(e) => return e,
    };

    let ffi_input = &ffi_sig.input;
    let ffi_output = &ffi_sig.output;
    let generics = ffi_sig.generics.iter();
    let generics2 = ffi_sig.generics.iter();
    let where_clause = ffi_sig.where_clause.iter();
    let where_clause2 = ffi_sig.where_clause.iter();
    let func_generics = &func.sig.generics;
    let idents = ffi_sig.input_idents;

    let call = if !is_async {
        quote! {
            #[allow(unused_unsafe)]
            unsafe { #ffi_name(#(#idents,)*) }.into()
        }
    } else {
        quote! {
            #[allow(unused_unsafe)]
            unsafe { (#ffi_name(#(#idents,)*)).await }.into()
        }
    };

    let results = quote! {
        #[inline(always)]
        #safety fn #ffi_name #(#generics)* (#ffi_input) -> #ffi_output #(#where_clause)* {

            unsafe extern "C" {
                #(#attrs)*
                #[link_name = #export_name]
                #safety fn #export_ident #(#generics2)* (#ffi_input) -> #ffi_output #(#where_clause2)*;
            }

            unsafe { #export_ident (#(#idents,)*) }
        }

        #[inline(always)]
        #(#attrs)*
        #vis #(#asyncness)* #safety fn #name #func_generics (#inputs) #output {
            #(
                let #idents = #idents.into();

            )*
            #call
        }
    };
    results
}
