use proc_macro2::TokenStream;
use quote::quote;
use syn::{Lifetime, PathArguments, Type};

#[inline]
pub fn lt_or_elided(lt: &Option<Lifetime>) -> TokenStream {
    match lt {
        Some(l) => quote!(#l),
        None => quote!('_),
    }
}
/// Best attempt to translate a given type into an FFI friendly type.
pub fn ty_translate_to_ffi(ty: Type) -> TokenStream {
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
            } else if let Type::Path(p) = &*reference_t.elem
                && p.path.segments.len() == 1
                && p.path.segments[0].ident == "str"
            {
                let lt = lt_or_elided(&reference_t.lifetime);
                if reference_t.mutability.is_some() {
                    quote!(libakernel::ffi::FFIStrMut<#lt>)
                } else {
                    quote!(libakernel::ffi::FFIStr<#lt>)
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
                let syn::GenericArgument::Type(ok) = &a.args[0] else {
                    unreachable!("too lazy to handle ts it wasn't even handled before")
                };
                let syn::GenericArgument::Type(err) = &a.args[1] else {
                    unreachable!("too lazy to handle ts it wasn't even handled before")
                };

                let ok = ty_translate_to_ffi(ok.clone());
                let err = ty_translate_to_ffi(err.clone());
                quote!(libakernel::ffi::FFIResult :: < #ok , #err >)
            } else {
                quote!(#p)
            }
        }
        k => quote!(#k),
    }
}

use proc_macro2::Span;
use syn::{Error, FnArg, Pat};
pub struct FFISig {
    /// The output type as FFI.
    pub output: TokenStream,
    /// The given #(#input:#ty,)* arguments as FFI
    pub input: TokenStream,
    /// All the `#input` identifiers
    pub input_idents: Vec<TokenStream>,

    pub generics: Option<TokenStream>,
    pub where_clause: Option<TokenStream>,
}

/// Collects a best attempt FFI signature for a given rust signature.
pub fn sig_to_ffi_sig(sig: &syn::Signature) -> Result<FFISig, TokenStream> {
    let mut arguments_idents = Vec::new();
    let mut translated_arguments = Vec::new();
    for i in sig.inputs.iter() {
        if let FnArg::Typed(t) = i {
            let translated = crate::misc::ty_translate_to_ffi(*t.ty.clone());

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
                return Err(e.into_compile_error().into());
            }

            let pat = &t.pat;
            translated_arguments.push(quote! {#pat : #translated});
        } else {
            return Err(Error::new(
                Span::call_site(),
                "#[export|import] unsupported argument kind",
            )
            .into_compile_error()
            .into());
        }
    }

    let return_ty = match &sig.output {
        syn::ReturnType::Default => quote! {()},
        syn::ReturnType::Type(_, t) => {
            let translated = crate::misc::ty_translate_to_ffi(*t.clone());

            if sig.asyncness.is_some() {
                quote! { libakernel::future::DynFut<'__fut, #translated> }
            } else {
                translated
            }
        }
    };

    let is_async = sig.asyncness.is_some();
    let has_lifetimes = sig.generics.lifetimes().next().is_some();
    let lifetimes = sig.generics.lifetimes();

    let mut generics = None;
    if is_async {
        generics = Some(quote! {<'__fut #(,#lifetimes)*>});
    } else if has_lifetimes {
        generics = Some(quote! {<#(#lifetimes,)*>});
    }
    let mut where_clause = None;

    if has_lifetimes && is_async {
        let lifetimes = sig.generics.lifetimes();
        where_clause = Some(quote! { where #(#lifetimes : '__fut)* })
    }

    Ok(FFISig {
        input: quote! { #(#translated_arguments,)*},
        input_idents: arguments_idents,
        output: return_ty,
        where_clause,
        generics,
    })
}
