//! FFI function/symbol exporting.

use std::ffi::CString;

use proc_macro2::TokenStream;
use quote::{format_ident, quote};
use syn::{ItemFn, ItemStatic};

pub fn expand_static(export_name: Option<String>, stat: ItemStatic) -> TokenStream {
    let name = &stat.ident;
    let name_str = export_name.unwrap_or_else(|| name.to_string());

    let cname = CString::new(name_str.clone()).unwrap();
    let uppercase_name = name.to_string().to_ascii_uppercase();
    let uppercase_name = &uppercase_name;

    let export_sym_name = format_ident!("EXPORT_{uppercase_name}");
    let export_sym_str = format_ident!("EXPORT_{uppercase_name}_STR");
    quote! {
        #[unsafe(export_name = #name_str)]
        #[used]
        #stat


        #[unsafe(link_section = ".exportstr")]
        #[used]
        static #export_sym_str : &'static core::ffi::CStr = #cname;

        #[unsafe(link_section = ".exportsym")]
        #[used]
        static #export_sym_name : libakernel::ffi::ExportedSym =  libakernel::ffi::ExportedSym {
            name: #export_sym_str as *const core::ffi::CStr as *const i8,
            name_len: (#export_sym_str).to_bytes().len(),
            addr: &raw const #name as *const (),
        };
    }
}
pub fn expand_fn(export_name: Option<String>, func: ItemFn) -> TokenStream {
    let name = &func.sig.ident;
    let name_str = export_name.unwrap_or_else(|| name.to_string());

    let cname = CString::new(name_str.clone()).unwrap();
    let uppercase_name = name.to_string().to_ascii_uppercase();
    let uppercase_name = &uppercase_name;

    let export_sym_name = format_ident!("EXPORT_{uppercase_name}");
    let export_sym_str = format_ident!("EXPORT_{uppercase_name}_STR");

    let ffi_name = format_ident!("ffi_{name}");

    // If extern "ABI" output as is with symbols exported and no_mangle
    if func.sig.abi.is_some() {
        quote! {
            #[unsafe(no_mangle)]
            #func

            #[unsafe(link_section = ".exportstr")]
            #[used]
            static #export_sym_str : &'static core::ffi::CStr = #cname;

            #[unsafe(link_section = ".exportsym")]
            #[used]
            static #export_sym_name : libakernel::ffi::ExportedSym =  libakernel::ffi::ExportedSym {
                name: #export_sym_str as *const core::ffi::CStr as *const i8,
                name_len: (#export_sym_str).to_bytes().len(),
                addr: #name as *const (),
            };
        }
    } else {
        let vis = &func.vis;
        let safety = &func.sig.safety;

        let ffi_sig = match crate::misc::sig_to_ffi_sig(&func.sig) {
            Ok(o) => o,
            Err(e) => return e,
        };

        let arguments_idents = &ffi_sig.input_idents;
        let is_async = func.sig.asyncness.is_some();
        let call = if !is_async {
            quote! {
                #[allow(unused_unsafe)]
                unsafe { #name(#(#arguments_idents,)*) }.into()
            }
        } else {
            quote! {
                #[allow(unused_unsafe)]
                unsafe { libakernel::future::DynFut::new(libakernel::future::map_fut(#name(#(#arguments_idents,)*), |o| o.into())) }
            }
        };

        let generics = ffi_sig.generics.iter();
        let where_clause = ffi_sig.where_clause.iter();
        let input = ffi_sig.input;
        let output = ffi_sig.output;

        let results = quote! {
            #[allow(non_snake_case)]
            #[inline]
            #func

            #[unsafe(export_name = #name_str)]
            #[allow(non_snake_case)]
            #vis #safety extern "C" fn #ffi_name #(#generics)* (#input) -> #output #(#where_clause)* {
                #(
                    let #arguments_idents = #arguments_idents.into();
                )*

                #call
            }

            #[unsafe(link_section = ".exportstr")]
            #[used]
            static #export_sym_str : &'static core::ffi::CStr = #cname;

            #[unsafe(link_section = ".exportsym")]
            #[used]
            static #export_sym_name : libakernel::ffi::ExportedSym =  libakernel::ffi::ExportedSym {
                name: #export_sym_str as *const core::ffi::CStr as *const i8,
                name_len: (#export_sym_str).to_bytes().len(),
                addr: #ffi_name as *const (),
            };
        };

        results
    }
}
