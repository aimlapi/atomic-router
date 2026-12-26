//! `#[admin_op]` and `#[admin_args]` proc-macros: one annotated function on `Control`
//! generates the REST route and the MCP admin tool metadata (P1, P4; D37, D63, D93, D105).

use proc_macro::TokenStream;
use quote::{format_ident, quote};
use syn::parse::{Parse, ParseStream};
use syn::punctuated::Punctuated;
use syn::spanned::Spanned;
use syn::{Fields, ImplItemFn, ItemStruct, LitStr, Token, Type};

/// Attribute arguments: `mcp = "...", method = "GET", path = "/plugins/{plugin_id}"`,
/// with an optional `status = 202` success status (default 200).
struct AdminOpArgs {
    mcp: LitStr,
    method: LitStr,
    path: LitStr,
    status: u16,
}

impl Parse for AdminOpArgs {
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let mut mcp = None;
        let mut method = None;
        let mut path = None;
        let mut status = None;
        let pairs = Punctuated::<syn::MetaNameValue, Token![,]>::parse_terminated(input)?;
        for pair in pairs {
            let key = pair
                .path
                .get_ident()
                .map(|ident| ident.to_string())
                .unwrap_or_default();
            if key == "status" {
                let rate = match &pair.value {
                    syn::Expr::Lit(syn::ExprLit {
                        lit: syn::Lit::Int(number),
                        ..
                    }) => number.base10_parse::<u16>()?,
                    other => {
                        return Err(syn::Error::new(other.span(), "expected an integer literal"));
                    }
                };
                status = Some(rate);
                continue;
            }
            let value = match &pair.value {
                syn::Expr::Lit(syn::ExprLit {
                    lit: syn::Lit::Str(text),
                    ..
                }) => text.clone(),
                other => {
                    return Err(syn::Error::new(other.span(), "expected a string literal"));
                }
            };
            match key.as_str() {
                "mcp" => mcp = Some(value),
                "method" => method = Some(value),
                "path" => path = Some(value),
                other => {
                    return Err(syn::Error::new(
                        pair.path.span(),
                        format!("unknown admin_op argument `{other}`"),
                    ));
                }
            }
        }
        Ok(AdminOpArgs {
            mcp: mcp.ok_or_else(|| syn::Error::new(input.span(), "missing `mcp`"))?,
            method: method.ok_or_else(|| syn::Error::new(input.span(), "missing `method`"))?,
            path: path.ok_or_else(|| syn::Error::new(input.span(), "missing `path`"))?,
            status: status.unwrap_or(200),
        })
    }
}

fn doc_comment(attrs: &[syn::Attribute]) -> String {
    let mut lines = Vec::new();
    for attr in attrs {
        if attr.path().is_ident("doc")
            && let syn::Meta::NameValue(meta) = &attr.meta
            && let syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(text),
                ..
            }) = &meta.value
        {
            lines.push(text.value().trim().to_string());
        }
    }
    lines.join("\n").trim().to_string()
}

/// `#[admin_op(mcp = "admin_plugins_get", method = "GET", path = "/plugins/{plugin_id}")]`
/// on one `async fn(&self, args: Args) -> Result<Output, RouterError>` method of `Control`.
///
/// Generates, next to the method: the axum handler and route registration, the flat MCP
/// input schema (`schemars::schema_for!(Args)`), the tool metadata (mcp name, method,
/// path, description from the doc comment) and a JSON-args caller for the MCP tool.
#[proc_macro_attribute]
pub fn admin_op(attr: TokenStream, item: TokenStream) -> TokenStream {
    let args = match syn::parse::<AdminOpArgs>(attr) {
        Ok(args) => args,
        Err(error) => return error.to_compile_error().into(),
    };
    let function = match syn::parse::<ImplItemFn>(item) {
        Ok(function) => function,
        Err(error) => return error.to_compile_error().into(),
    };
    let description = doc_comment(&function.attrs);
    if description.is_empty() {
        return syn::Error::new(
            function.sig.span(),
            "an admin op needs a doc comment (the MCP tool description, D105)",
        )
        .to_compile_error()
        .into();
    }
    let fn_name = function.sig.ident.clone();
    let method = args.method.value();
    let method_ident = match method.as_str() {
        "GET" => format_ident!("get"),
        "POST" => format_ident!("post"),
        "PUT" => format_ident!("put"),
        "DELETE" => format_ident!("delete"),
        other => {
            return syn::Error::new(args.method.span(), format!("unsupported method {other}"))
                .to_compile_error()
                .into();
        }
    };

    // Second argument type: `Args`.
    let mut args_type: Option<Type> = None;
    for input in &function.sig.inputs {
        if let syn::FnArg::Typed(pat_type) = input
            && args_type.is_none()
            && !matches!(&*pat_type.pat, syn::Pat::Ident(pat) if pat.ident == "self")
        {
            args_type = Some((*pat_type.ty).clone());
        }
    }
    let Some(args_type) = args_type else {
        return syn::Error::new(function.sig.span(), "admin op needs an args parameter")
            .to_compile_error()
            .into();
    };

    let handler = format_ident!("__admin_op_{fn_name}_handler");
    let route = format_ident!("__admin_op_{fn_name}_route");
    let meta = format_ident!("__admin_op_{fn_name}_meta");
    let schema = format_ident!("__admin_op_{fn_name}_schema");
    let call = format_ident!("__admin_op_{fn_name}_call");

    let mcp = args.mcp.value();
    let path = args.path.value();
    let status = args.status;
    let full_path = format!("/api/v1/admin{path}");

    let generated = quote! {
        #function

        #[doc(hidden)]
        pub(crate) async fn #handler(
            axum::extract::State(ctl): axum::extract::State<std::sync::Arc<crate::Control>>,
            request: axum::extract::Request,
        ) -> axum::response::Response {
            let args = match crate::router::extract_args::<#args_type>(
                request,
                #full_path,
                #method,
                <#args_type>::FIELDS,
                ctl.body_limit_bytes,
            )
            .await
            {
                Ok(args) => args,
                Err(error) => {
                    tracing::info!(
                        op = #mcp,
                        surface = "rest",
                        ok = false,
                        error_code = %error.code,
                        "admin op"
                    );
                    return crate::router::error_response(&error);
                }
            };
            let result = ctl.#fn_name(args).await;
            match &result {
                Ok(_) => tracing::info!(op = #mcp, surface = "rest", ok = true, "admin op"),
                Err(error) => tracing::info!(
                    op = #mcp,
                    surface = "rest",
                    ok = false,
                    error_code = %error.code,
                    "admin op"
                ),
            }
            crate::router::result_response_with_status(result, #status)
        }

        #[doc(hidden)]
        pub(crate) fn #route(
            router: axum::Router<std::sync::Arc<crate::Control>>,
        ) -> axum::Router<std::sync::Arc<crate::Control>> {
            router.route(#full_path, axum::routing::#method_ident(Self::#handler))
        }

        #[doc(hidden)]
        pub(crate) fn #schema() -> serde_json::Value {
            serde_json::to_value(schemars::schema_for!(#args_type)).unwrap_or(serde_json::Value::Null)
        }

        #[doc(hidden)]
        pub(crate) fn #meta() -> crate::router::AdminOpMeta {
            crate::router::AdminOpMeta {
                mcp: #mcp,
                method: #method,
                path: #full_path,
                description: #description,
                schema: Self::#schema,
            }
        }

        #[doc(hidden)]
        pub(crate) async fn #call(
            ctl: &crate::Control,
            args: serde_json::Value,
        ) -> Result<serde_json::Value, atomic_router_shared::error::RouterError> {
            let args: #args_type = match serde_json::to_string(&args)
                .map_err(|error| (String::new(), error.to_string()))
                .and_then(|text| {
                    let mut de = serde_json::Deserializer::from_str(&text);
                    serde_path_to_error::deserialize(&mut de).map_err(|error| {
                        let path = error.path().to_string();
                        let field = if !path.is_empty() && path != "." {
                            path.split('.').next().unwrap_or_default().to_string()
                        } else {
                            // Missing-field errors have no path; extract `field`.
                            let message = error.inner().to_string();
                            message
                                .split('`')
                                .nth(1)
                                .unwrap_or_default()
                                .to_string()
                        };
                        (field, error.inner().to_string())
                    })
                })
            {
                Ok(args) => args,
                Err((field, message)) => {
                    tracing::info!(
                        op = #mcp,
                        surface = "mcp",
                        ok = false,
                        error_code = "invalid_request",
                        "admin op"
                    );
                    let error = atomic_router_shared::error::RouterError::new(
                        atomic_router_shared::error::ErrorKind::InvalidRequest,
                        message,
                    );
                    let error = if field.is_empty() { error } else { error.with_field(field.as_str()) };
                    return Err(error);
                }
            };
            let result = ctl.#fn_name(args).await;
            match &result {
                Ok(_) => tracing::info!(op = #mcp, surface = "mcp", ok = true, "admin op"),
                Err(error) => tracing::info!(
                    op = #mcp,
                    surface = "mcp",
                    ok = false,
                    error_code = %error.code,
                    "admin op"
                ),
            }
            match result {
                Ok(output) => serde_json::to_value(output).map_err(|error| {
                    atomic_router_shared::error::RouterError::new(
                        atomic_router_shared::error::ErrorKind::Internal,
                        error.to_string(),
                    )
                }),
                Err(error) => Err(error),
            }
        }
    };
    generated.into()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArgSource {
    Default,
    Path,
    Query,
    Body,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArgKind {
    String,
    Bool,
    Number,
}

fn parse_arg_attr(attrs: &[syn::Attribute]) -> syn::Result<ArgSource> {
    let mut source = ArgSource::Default;
    for attr in attrs {
        if attr.path().is_ident("arg") {
            let mut found = None;
            attr.parse_nested_meta(|meta| {
                if meta.path.is_ident("path") {
                    found = Some(ArgSource::Path);
                } else if meta.path.is_ident("query") {
                    found = Some(ArgSource::Query);
                } else if meta.path.is_ident("body") {
                    found = Some(ArgSource::Body);
                } else {
                    return Err(meta.error("expected path, query or body"));
                }
                Ok(())
            })?;
            if let Some(found) = found {
                source = found;
            }
        }
    }
    Ok(source)
}

fn classify(ty: &Type) -> (bool, ArgKind) {
    // Returns (optional, query-kind).
    if let Type::Path(path) = ty
        && let Some(segment) = path.path.segments.last()
        && segment.ident == "Option"
        && let syn::PathArguments::AngleBracketed(bracketed) = &segment.arguments
        && let Some(syn::GenericArgument::Type(inner)) = bracketed.args.first()
    {
        let (_, kind) = classify(inner);
        return (true, kind);
    }
    let name = match ty {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string())
            .unwrap_or_default(),
        _ => String::new(),
    };
    let kind = match name.as_str() {
        "bool" => ArgKind::Bool,
        "i8" | "i16" | "i32" | "i64" | "i128" | "isize" | "u8" | "u16" | "u32" | "u64" | "u128"
        | "usize" => ArgKind::Number,
        _ => ArgKind::String,
    };
    (false, kind)
}

/// `#[admin_args]` on the argument struct of an `#[admin_op]`: strips the `#[arg(...)]`
/// helper attributes and emits `<Args>::FIELDS` for the macro-generated extractor.
#[proc_macro_attribute]
pub fn admin_args(_attr: TokenStream, item: TokenStream) -> TokenStream {
    let parsed = match syn::parse::<ItemStruct>(item) {
        Ok(parsed) => parsed,
        Err(error) => return error.to_compile_error().into(),
    };
    let ident = parsed.ident.clone();
    let Fields::Named(fields) = &parsed.fields else {
        return syn::Error::new(parsed.span(), "admin_args needs a struct with named fields")
            .to_compile_error()
            .into();
    };
    let mut cleaned_fields = Vec::new();
    let mut descriptors = Vec::new();
    for field in &fields.named {
        let name = field.ident.as_ref().unwrap().to_string();
        let source = match parse_arg_attr(&field.attrs) {
            Ok(source) => source,
            Err(error) => return error.to_compile_error().into(),
        };
        let source_tokens = match source {
            ArgSource::Default => quote!(crate::router::ArgSource::Default),
            ArgSource::Path => quote!(crate::router::ArgSource::Path),
            ArgSource::Query => quote!(crate::router::ArgSource::Query),
            ArgSource::Body => quote!(crate::router::ArgSource::Body),
        };
        let (optional, kind) = classify(&field.ty);
        let kind_tokens = match kind {
            ArgKind::String => quote!(crate::router::ArgKind::String),
            ArgKind::Bool => quote!(crate::router::ArgKind::Bool),
            ArgKind::Number => quote!(crate::router::ArgKind::Number),
        };
        descriptors.push(quote! {
            crate::router::ArgField {
                name: #name,
                source: #source_tokens,
                optional: #optional,
                kind: #kind_tokens,
            }
        });
        let attrs: Vec<_> = field
            .attrs
            .iter()
            .filter(|attr| !attr.path().is_ident("arg"))
            .collect();
        let field_ident = field.ident.as_ref().unwrap();
        let field_ty = &field.ty;
        cleaned_fields.push(quote!(#(#attrs)* #field_ident: #field_ty));
    }

    let attrs = &parsed.attrs;
    let vis = &parsed.vis;
    let generics = &parsed.generics;
    let out = quote! {
        #(#attrs)*
        #vis struct #ident #generics {
            #(#cleaned_fields,)*
        }

        impl #ident {
            #[doc(hidden)]
            pub const FIELDS: &'static [crate::router::ArgField] = &[#(#descriptors),*];
        }
    };
    out.into()
}
