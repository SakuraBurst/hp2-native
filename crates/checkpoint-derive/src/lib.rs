//! Derives the explicit, versioned native checkpoint field codec.
#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]
use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::{Data, DeriveInput, Fields, parse_macro_input, parse_quote};

fn policy(attr: &syn::Attribute) -> syn::Result<(bool, Option<syn::Path>)> {
    let expression = attr.parse_args::<syn::Expr>()?;
    match expression {
        syn::Expr::Path(path) if path.path.is_ident("empty") => Ok((true, None)),
        syn::Expr::Call(call)
            if matches!(&*call.func,syn::Expr::Path(p) if p.path.is_ident("identity"))
                && call.args.len() == 1 =>
        {
            match call.args.first() {
                Some(syn::Expr::Path(path)) if path.qself.is_none() => {
                    Ok((false, Some(path.path.clone())))
                }
                _ => Err(syn::Error::new_spanned(
                    attr,
                    "identity requires a namespace type path",
                )),
            }
        }
        _ => Err(syn::Error::new_spanned(
            attr,
            "expected snapshot(empty) or snapshot(identity(Namespace))",
        )),
    }
}

/// Encodes every field in declaration order; no memory layout or host pointer bits are stored.
#[proc_macro_derive(Snapshot, attributes(snapshot))]
pub fn snapshot(input: TokenStream) -> TokenStream {
    let input = parse_macro_input!(input as DeriveInput);
    let fields: Vec<_> = match &input.data {
        Data::Struct(s) => s.fields.iter().collect(),
        Data::Enum(e) => e.variants.iter().flat_map(|v| v.fields.iter()).collect(),
        Data::Union(_) => Vec::new(),
    };
    for field in fields {
        let attrs: Vec<_> = field
            .attrs
            .iter()
            .filter(|a| a.path().is_ident("snapshot"))
            .collect();
        if attrs.len() > 1 {
            return syn::Error::new_spanned(field, "duplicate snapshot field policy")
                .to_compile_error()
                .into();
        }
        for attr in attrs {
            if let Err(error) = policy(attr) {
                return error.to_compile_error().into();
            }
        }
    }
    let name = input.ident;
    let mut generic = input.generics;
    for p in generic.type_params_mut() {
        p.bounds.push(parse_quote!(hp2_checkpoint::Snapshot));
    }
    let (ig, tg, wc) = generic.split_for_impl();
    let field_ops = |fields: &Fields| {
        let mut writes = Vec::new();
        let mut reads = Vec::new();
        let mut bindings = Vec::new();
        for (i, f) in fields.iter().enumerate() {
            let binding = f
                .ident
                .clone()
                .unwrap_or_else(|| format_ident!("field_{i}"));
            let (empty, domain) = f
                .attrs
                .iter()
                .find(|a| a.path().is_ident("snapshot"))
                .and_then(|a| policy(a).ok())
                .unwrap_or((false, None));
            writes.push(if empty {
                quote! {hp2_checkpoint::empty_encode(#binding, encoder)?;}
            } else if let Some(domain) = &domain {
                quote! {hp2_checkpoint::encode_identity::<#domain,_>(#binding,encoder)?;}
            } else {
                quote! {hp2_checkpoint::Snapshot::encode(#binding, encoder)?;}
            });
            let value = if empty {
                quote! {hp2_checkpoint::empty_decode(decoder)?}
            } else if let Some(domain) = &domain {
                quote! {hp2_checkpoint::decode_identity::<#domain,_>(decoder)?}
            } else {
                quote! {hp2_checkpoint::Snapshot::decode(decoder)?}
            };
            reads.push(match fields {
                Fields::Named(_) => quote! {#binding: #value},
                _ => quote! {#value},
            });
            bindings.push(binding);
        }
        (writes, reads, bindings)
    };
    let make =
        |path: proc_macro2::TokenStream, fields: &Fields, values: Vec<proc_macro2::TokenStream>| {
            match fields {
                Fields::Named(_) => quote! {#path { #(#values),* }},
                Fields::Unnamed(_) => quote! {#path ( #(#values),* )},
                Fields::Unit => path,
            }
        };
    let (enc, dec) = match input.data {
        Data::Struct(s) => {
            let (writes, reads, bindings) = field_ops(&s.fields);
            let access: Vec<_> = s
                .fields
                .iter()
                .enumerate()
                .zip(&bindings)
                .map(|((i, f), b)| {
                    if let Some(n) = &f.ident {
                        quote! {let #b=&self.#n;}
                    } else {
                        let n = syn::Index::from(i);
                        quote! {let #b=&self.#n;}
                    }
                })
                .collect();
            let constructor = make(quote! {Self}, &s.fields, reads);
            (
                quote! {#(#access)* #(#writes)* Ok(())},
                quote! {Ok(#constructor)},
            )
        }
        Data::Enum(e) => {
            let mut ea = Vec::new();
            let mut da = Vec::new();
            for (i, v) in e.variants.iter().enumerate() {
                let id = &v.ident;
                let tag = i as u32;
                let (writes, reads, bindings) = field_ops(&v.fields);
                let pattern = make(
                    quote! {Self::#id},
                    &v.fields,
                    bindings.iter().map(|b| quote! {#b}).collect(),
                );
                let constructor = make(quote! {Self::#id}, &v.fields, reads);
                ea.push(quote!{#pattern=>{hp2_checkpoint::Snapshot::encode(&#tag,encoder)?;#(#writes)*Ok(())}});
                da.push(quote! {#tag=>Ok(#constructor)});
            }
            (
                quote! {match self {#(#ea),*}},
                quote! {match <u32 as hp2_checkpoint::Snapshot>::decode(decoder)? {#(#da),*, _=>Err(hp2_checkpoint::Error::new("invalid enum tag"))}},
            )
        }
        Data::Union(_) => {
            return syn::Error::new_spanned(name, "snapshot unions are forbidden")
                .to_compile_error()
                .into();
        }
    };
    quote!{impl #ig hp2_checkpoint::Snapshot for #name #tg #wc {
        fn encode(&self,encoder:&mut hp2_checkpoint::Encoder)->Result<(),hp2_checkpoint::Error>{#enc}
        fn decode(decoder:&mut hp2_checkpoint::Decoder<'_>)->Result<Self,hp2_checkpoint::Error>{decoder.scope(|decoder|{#dec})}
    }}.into()
}

/// Builds the fixed checkpoint literal dictionary from the production Rust schema sources.
/// This runs at compilation; runtime does not open source files or research directories.
/// Tests, examples and benchmarks are excluded because edits there do not rebuild the
/// dependent runtime, which would make its dictionary depend on build history.
#[proc_macro]
pub fn snapshot_strings(input: TokenStream) -> TokenStream {
    fn tokens(stream: proc_macro2::TokenStream, out: &mut std::collections::BTreeSet<String>) {
        for t in stream {
            match t {
                proc_macro2::TokenTree::Group(g) => tokens(g.stream(), out),
                proc_macro2::TokenTree::Literal(l) => {
                    if let Ok(s) = syn::parse2::<syn::LitStr>(quote! {#l}) {
                        out.insert(s.value());
                    }
                }
                _ => {}
            }
        }
    }
    fn walk(
        path: &std::path::Path,
        out: &mut std::collections::BTreeSet<String>,
    ) -> Result<(), String> {
        let entries = std::fs::read_dir(path).map_err(|e| e.to_string())?;
        for entry in entries {
            let p = entry.map_err(|e| e.to_string())?.path();
            if p.is_dir() {
                if p.file_name()
                    .is_some_and(|name| name == "tests" || name == "examples" || name == "benches")
                {
                    continue;
                }
                walk(&p, out)?;
            } else if p.extension().is_some_and(|e| e == "rs") {
                let source = std::fs::read_to_string(&p).map_err(|e| e.to_string())?;
                tokens(
                    source
                        .parse()
                        .map_err(|e: proc_macro2::LexError| e.to_string())?,
                    out,
                );
            }
        }
        Ok(())
    }
    let input = parse_macro_input!(input as syn::LitStr);
    let root = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default())
        .join(input.value());
    let mut strings = std::collections::BTreeSet::new();
    if let Err(e) = walk(&root, &mut strings) {
        return syn::Error::new_spanned(input, e).to_compile_error().into();
    }
    let values: Vec<_> = strings
        .iter()
        .map(|s| syn::LitStr::new(s, proc_macro2::Span::call_site()))
        .collect();
    quote! {&[#(#values),*]}.into()
}
