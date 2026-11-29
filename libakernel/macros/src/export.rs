//! FFI function/symbol exporting.

use std::ffi::CString;

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{Error, FnArg, ItemFn, Lifetime, Pat, PathArguments, Type};

fn lt_or_elided(lt: &Option<Lifetime>) -> TokenStream {
    match lt {
        Some(l) => quote!(#l),
        None => quote!('_),
    }
}

/// Best attempt to translate a given type into an FFI friendly type.
fn translate_ty(ty: Type) -> TokenStream {
    match ty {
        Type::Reference(reference_t) => {
            if let Type::Slice(slic_site) = &*reference_t.elem {
                let elem = &*slic_site.elem;

                let lt = lt_or_elided(&reference_t.lifetime);
                if reference_t.mutability.is_some() {
                    quote!(libakernel::ffi::FFISliceMut<#lt, #elem>)
                } else {
                    quote!(libakernel::ffi::FFISlice<#lt, #elem>)
                }
            } else {
                quote!(#reference_t)
            }
        }
        Type::Path(p) => {
            if p.path.segments.len() == 1
                && p.path.segments[0].ident == "Result"
                && let PathArguments::AngleBracketed(ref a) = p.path.segments[0].arguments
                && a.args.len() == 2
            {
                quote!(libakernel::ffi::FFIResult #a)
            } else {
                quote!(#p)
            }
        }
        k => quote!(#k),
    }
}

pub fn expand(func: ItemFn) -> TokenStream {
    let name = &func.sig.ident;
    let name_str = name.to_string();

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

        let mut arguments_idents = Vec::new();
        let mut translated_arguments = Vec::new();
        for i in func.sig.inputs.iter() {
            if let FnArg::Typed(t) = i {
                let translated = translate_ty(*t.ty.clone());

                fn pat_to_idents(t: &Pat, v: &mut Vec<TokenStream>) -> Result<(), Error> {
                    match t {
                        Pat::Ident(i) => v.push(quote! {#i}),
                        Pat::Tuple(p) => {
                            for ele in p.elems.iter() {
                                pat_to_idents(ele, v)?
                            }
                        }
                        _ => {
                            return Err(Error::new(
                                Span::call_site(),
                                "#[export] unexpected input pattern",
                            ));
                        }
                    }

                    Ok(())
                }

                if let Err(e) = pat_to_idents(&*t.pat, &mut arguments_idents) {
                    return e.into_compile_error().into();
                }

                let pat = &t.pat;
                translated_arguments.push(quote! {#pat : #translated});
            } else {
                return Error::new(Span::call_site(), "#[export] unsupported argument kind")
                    .into_compile_error()
                    .into();
            }
        }

        let return_ty = match &func.sig.output {
            syn::ReturnType::Default => quote! {()},
            syn::ReturnType::Type(_, t) => translate_ty(*t.clone()),
        };

        quote! {
            #[allow(non_snake_case)]
            #[inline]
            #func

            #[unsafe(export_name = #name_str)]
            #[allow(non_snake_case)]
            #vis extern "C" fn #ffi_name (#(#translated_arguments,)*) -> #return_ty {
                #(
                    let #arguments_idents = #arguments_idents.into();
                )*

                #name(#(#arguments_idents,)*).into()
            }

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
    }
}
