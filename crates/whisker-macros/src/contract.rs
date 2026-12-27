//! `#[whisker::module]`, `#[whisker::methods]`, `#[whisker::handlers]` and `#[whisker::data]`.

use proc_macro2::{Ident, TokenStream};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::{Item, ItemFn, ItemImpl, ItemStruct, ItemTrait, Result, TraitItem, parse_quote};
use whisker_macro_syntax::contract::{self, DataKind, Method, Part, Type};

pub(crate) struct NoArguments;

impl Parse for NoArguments {
    fn parse(input: ParseStream<'_>) -> Result<Self> {
        if input.is_empty() {
            return Ok(Self);
        }
        Err(input.error("this attribute takes no arguments"))
    }
}

pub(crate) fn module(item: ItemStruct) -> Result<TokenStream> {
    let name = contract::parse_module(&item)?;
    let ItemStruct {
        attrs, vis, fields, ..
    } = &item;
    let fields: Vec<_> = fields.iter().collect();
    let names = fields.iter().map(|field| &field.ident);
    let count = fields.len();
    let created = fields.iter().map(|field| {
        let (name, ty) = (&field.ident, &field.ty);
        quote!(#name: <#ty as __m::ModuleField>::create())
    });
    Ok(quote! {
        #(#attrs)*
        #[derive(Clone, Copy)]
        #vis struct #name {
            #(#fields,)*
            __id: ::whisker::__module::Id,
        }

        const _: () = {
            use ::whisker::__module as __m;

            impl __m::Module for #name {
                fn from_id(id: __m::Id) -> Self {
                    Self {
                        #(#created,)*
                        __id: id,
                    }
                }

                fn id(self) -> __m::Id {
                    self.__id
                }

                fn move_fields(
                    self,
                    owner: ::whisker::Owner,
                ) -> ::std::option::Option<::whisker::Owner> {
                    let owners = [#(__m::ModuleField::move_to(self.#names, owner)),*];
                    let owners: [::std::option::Option<::whisker::Owner>; #count] = owners;
                    owners.into_iter().flatten().next()
                }
            }
        };
    })
}

pub(crate) fn handlers(item: ItemImpl) -> Result<TokenStream> {
    let handlers = contract::parse_handlers(&item)?;
    let object = &handlers.object;
    let object_name = object.to_string();
    let check = check_value(&handlers.parts());

    let mut declared = Vec::new();
    let mut sent = Vec::new();
    let mut received = Vec::new();
    let mut functions = Vec::new();
    for (number, handler) in (0u32..).zip(&handlers.handlers) {
        let name = &handler.name;
        let function = quote::format_ident!("call_{number}");
        let types: Vec<_> = handler
            .arguments
            .iter()
            .map(|(_, ty)| rust_type(ty))
            .collect();
        let names: Vec<_> = (0..types.len())
            .map(|index| quote::format_ident!("a{index}"))
            .collect();
        let public = handler.arguments.iter().map(|(name, _)| name);
        declared.push(quote!(fn #name(&self, #(#public: #types),*);));
        sent.push(quote! {
            fn #name(&self, #(#names: #types),*) {
                self.__notify(move |object| #function(object, #(#names),*));
            }
        });
        received.push(quote! {
            #number => #function(self, #(<#types as __m::Field>::read(reader)),*)
        });
        // Hot Reload replaces the closure, and one that captures only a pointer-sized value is
        // not replaced, so the arguments are captured even when there are none.
        functions.push(quote! {
            fn #function(object: #object, #(#names: #types),*) {
                let mut arguments = ::std::option::Option::Some((#(#names,)*));
                ::whisker::__hot::call(move || {
                    if let ::std::option::Option::Some((#(#names,)*)) = arguments.take() {
                        object.#name(#(#names),*);
                    }
                })
            }
        });
    }

    Ok(quote! {
        #item

        const _: () = {
            use ::whisker::__module as __m;

            /// What `Handlers` offers to a Rust implementation. A method of a `dyn` trait needs no import.
            pub trait Calls {
                #(#declared)*
            }

            impl Calls for __m::Handlers<#object> {
                #(#sent)*
            }

            #(#functions)*

            #[allow(private_interfaces)]
            impl __m::Handled for #object {
                const CHECK: u64 = #check;
                type Calls = dyn Calls;

                fn calls(handlers: &__m::Handlers<Self>) -> &Self::Calls {
                    handlers
                }

                #[allow(unused_variables)]
                fn receive(self, handler: u32, reader: &mut __m::Reader<'_>) {
                    match handler {
                        #(#received,)*
                        other => __m::unknown_handler(#object_name, other),
                    }
                }
            }
        };
    })
}

pub(crate) fn data(item: Item) -> Result<TokenStream> {
    let data = contract::parse_data(&item)?;
    let name = &data.name;
    let check = check_value(&data.parts());
    let (read, argument) = match &data.kind {
        DataKind::Struct(fields) => {
            let fields = fields.iter().map(|(field, _)| field);
            (
                quote!(Self { #(#fields: __m::Field::read(reader),)* }),
                quote!(),
            )
        }
        DataKind::Enum(cases) => {
            let positions: Vec<_> = (0..cases.len() as u32).collect();
            (
                quote!(match reader.position() {
                    #(#positions => Self::#cases,)*
                    other => __m::unknown_case(::std::stringify!(#name), other),
                }),
                quote! {
                    impl __m::Case for #name {
                        fn position(&self) -> u32 {
                            match self {
                                #(Self::#cases => #positions,)*
                            }
                        }
                    }
                },
            )
        }
    };
    Ok(quote! {
        #item

        const _: () = {
            use ::whisker::__module as __m;

            impl __m::Shape for #name {
                const CHECK: u64 = #check;
            }

            impl __m::Field for #name {
                fn read(reader: &mut __m::Reader<'_>) -> Self {
                    #read
                }
            }

            #argument

            impl __m::Returned for #name {
                fn from_answer(answer: __m::Answer) -> Self {
                    __m::unpack(&answer)
                }
            }
        };
    })
}

pub(crate) fn methods(object: Ident, mut item: ItemTrait) -> Result<TokenStream> {
    let methods = contract::parse_methods(object, &item)?;
    let object = &methods.object;
    let object_name = object.to_string();
    let trait_name = &methods.trait_name;
    let visibility = item.vis.clone();
    let check = check_value(&methods.parts());

    let linked = linked_hosts()?.into_iter().map(|(condition, module)| {
        quote! {
            #[cfg(#condition)]
            return ::std::option::Option::Some(
                <#object as __m::Hosts<#module::#object>>::constructor(
                    ::std::rc::Rc::new(|_, _| {}),
                ),
            );
        }
    });
    let linked = quote!(#(#linked)*);

    let documentation = |method: &Method| {
        let source = item.items.iter().find_map(|item| match item {
            TraitItem::Fn(function) if function.sig.ident == method.name => Some(function),
            _ => None,
        });
        let attributes = source
            .expect("the method came from this trait")
            .attrs
            .iter();
        attributes.cloned().collect::<Vec<_>>()
    };

    let new = methods.constructor();
    let new_documentation = documentation(new);
    let new_arguments = parameters(new);
    let new_names: Vec<_> = new.arguments.iter().map(|(name, _)| name).collect();
    let new_types: Vec<_> = new.arguments.iter().map(|(_, ty)| rust_type(ty)).collect();
    let new_crossing = boundary(new, quote!(__id));
    let create = contract::CREATE;

    let calls = methods.numbered().map(|(number, method)| {
        let documentation = documentation(method);
        let name = &method.name;
        let arguments = parameters(method);
        let value = rust_type(&method.output);
        let mut crossing = boundary(method, quote!(self.__id));
        if method.is_async {
            crossing.push(quote!(__m::Argument::Call(0)));
            let owned = method.arguments.iter().map(|(name, ty)| match ty {
                Type::Str => quote!(::std::string::String::from(#name)),
                _ => quote!(#name),
            });
            return quote! {
                #(#documentation)*
                #visibility async fn #name(&self, #(#arguments),*)
                    -> ::std::result::Result<#value, __m::ModuleError>
                {
                    __m::wait(
                        self.__id,
                        #number,
                        &mut [#(#crossing),*],
                        |__implementation: &::std::rc::Rc<dyn Calls>| {
                            Calls::#name(::std::rc::Rc::clone(__implementation), #(#owned),*)
                        },
                    )
                    .await
                }
            };
        }
        let names = method.arguments.iter().map(|(name, _)| name);
        let (output, function) = if method.fallible {
            (
                quote!(-> ::std::result::Result<#value, __m::ModuleError>),
                quote!(call),
            )
        } else {
            (quote!(), quote!(run))
        };
        let full_name = format!("{object}::{name}");
        quote! {
            #(#documentation)*
            #visibility fn #name(&self, #(#arguments),*) #output {
                __m::#function(
                    #full_name,
                    self.__id,
                    #number,
                    &[#(#crossing),*],
                    |__implementation: &::std::rc::Rc<dyn Calls>| {
                        Calls::#name(&**__implementation, #(#names),*)
                    },
                )
            }
        }
    });
    let calls = quote!(#(#calls)*);

    let (declared, forwarded): (Vec<_>, Vec<_>) = methods
        .numbered()
        .map(|(_, method)| {
            let name = &method.name;
            let names: Vec<_> = method.arguments.iter().map(|(name, _)| name).collect();
            let value = rust_type(&method.output);
            if !method.is_async {
                let arguments = parameters(method);
                let output = method
                    .fallible
                    .then(|| quote!(-> ::std::result::Result<#value, __m::ModuleError>));
                let signature = quote!(fn #name(&self, #(#arguments),*) #output);
                return (
                    quote!(#signature;),
                    quote!(#signature { <__H as #trait_name>::#name(self, #(#names),*) }),
                );
            }
            let arguments = method.arguments.iter().map(|(name, ty)| match ty {
                Type::Str => quote!(#name: ::std::string::String),
                ty => {
                    let ty = rust_type(ty);
                    quote!(#name: #ty)
                }
            });
            let signature = quote! {
                fn #name(self: ::std::rc::Rc<Self>, #(#arguments),*) -> __m::HostFuture<#value>
            };
            let passed = method.arguments.iter().map(|(name, ty)| match ty {
                Type::Str => quote!(&#name),
                _ => quote!(#name),
            });
            (
                quote!(#signature;),
                quote!(#signature {
                    ::std::boxed::Box::pin(async move {
                        <__H as #trait_name>::#name(&*self, #(#passed),*).await
                    })
                }),
            )
        })
        .unzip();

    for trait_item in &mut item.items {
        if let TraitItem::Fn(function) = trait_item
            && function.sig.ident == "new"
        {
            function
                .sig
                .inputs
                .insert(0, parse_quote!(context: ::whisker::ModuleContext<#object>));
            function
                .sig
                .generics
                .make_where_clause()
                .predicates
                .push(parse_quote!(Self: ::std::marker::Sized));
        }
    }

    let allow = methods
        .numbered()
        .any(|(_, method)| method.is_async)
        .then(|| quote!(#[allow(async_fn_in_trait)]));

    Ok(quote! {
        #allow
        #item

        const _: () = {
            use ::whisker::__module as __m;

            /// The contract's trait in a form that `dyn` accepts.
            trait Calls {
                #(#declared)*
            }

            impl<__H: #trait_name + 'static> Calls for __H {
                #(#forwarded)*
            }

            type Constructor = ::std::rc::Rc<
                dyn Fn(
                    __m::ModuleContext<#object>,
                    #(#new_types),*
                ) -> ::std::result::Result<::std::rc::Rc<dyn Calls>, __m::ModuleError>,
            >;

            impl __m::Object for #object {
                const NAME: &'static str = ::std::concat!(
                    ::std::env!("CARGO_PKG_NAME"), ":", #object_name
                );
                const CHECK: u64 = __m::object_check(#check, &<Self as __m::Object>::HANDLERS);
                const HANDLERS: ::std::option::Option<__m::HandlerTable<Self>> = {
                    #[allow(unused_imports)]
                    use __m::NotHandled as _;
                    __m::Probe::<#object>::HANDLERS
                };

                #[allow(unreachable_code)]
                fn linked() -> ::std::option::Option<::std::rc::Rc<dyn ::std::any::Any>> {
                    // Cargo does not rebuild a crate when only its metadata changes.
                    const _: &[u8] = ::std::include_bytes!(::std::concat!(
                        ::std::env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"
                    ));
                    #linked
                    ::std::option::Option::None
                }
            }

            impl<__H: #trait_name + 'static> __m::Hosts<__H> for #object {
                fn constructor(
                    created: __m::Created<__H>,
                ) -> ::std::rc::Rc<dyn ::std::any::Any> {
                    let constructor: Constructor = ::std::rc::Rc::new(
                        move |context: __m::ModuleContext<#object>, #(#new_arguments),*| {
                            let id = context.id();
                            let implementation =
                                ::std::rc::Rc::new(<__H as #trait_name>::new(context, #(#new_names),*)?);
                            created(id, &implementation);
                            Ok(implementation as ::std::rc::Rc<dyn Calls>)
                        },
                    );
                    ::std::rc::Rc::new(constructor)
                }
            }

            #[allow(dead_code)]
            impl #object {
                #(#new_documentation)*
                #visibility fn new(#(#new_arguments),*)
                    -> ::std::result::Result<Self, __m::ModuleError>
                {
                    __m::create(
                        |__id, __native| __native.call(#create, &[#(#new_crossing),*]),
                        |__constructor, __context| {
                            let __constructor = __constructor
                                .downcast_ref::<Constructor>()
                                .expect("the constructor has the type this macro gave it");
                            let implementation = __constructor(__context, #(#new_names),*)?;
                            Ok(::std::rc::Rc::new(implementation)
                                as ::std::rc::Rc<dyn ::std::any::Any>)
                        },
                    )
                }

                #calls

                /// Ends the object before its Owner does. A second call does nothing.
                #visibility fn close(&self) {
                    __m::close(self.__id)
                }

                /// Keeps the object beyond the component that created it.
                #visibility fn shared(&self) -> ::whisker::Shared<Self> {
                    __m::share(*self)
                }
            }
        };
    })
}

pub(crate) fn test(mut function: ItemFn) -> Result<TokenStream> {
    if function.sig.asyncness.take().is_none() {
        return Err(syn::Error::new_spanned(
            &function.sig,
            "`#[whisker::test]` needs an `async fn`",
        ));
    }
    if let Some(input) = function.sig.inputs.first() {
        return Err(syn::Error::new_spanned(input, "a test takes no arguments"));
    }
    let ItemFn {
        attrs,
        vis,
        sig,
        block,
    } = function;
    let name = &sig.ident;
    let output = &sig.output;
    let test: syn::Attribute = parse_quote!(#[::core::prelude::v1::test]);
    Ok(quote! {
        #test
        #(#attrs)*
        #vis fn #name() #output {
            ::whisker::test::__run(async move #block)
        }
    })
}

/// The `module = "…"` entries of the crate being compiled, with the target each one is for.
fn linked_hosts() -> Result<Vec<(TokenStream, syn::Path)>> {
    let Some(source) = std::env::var_os("CARGO_MANIFEST_DIR").and_then(|directory| {
        std::fs::read_to_string(std::path::Path::new(&directory).join("Cargo.toml")).ok()
    }) else {
        return Ok(Vec::new());
    };
    contract::rust_modules(&source)
        .into_iter()
        .map(|(platform, module)| {
            let condition = match platform.as_str() {
                "web" => quote!(target_arch = "wasm32"),
                other => quote!(target_os = #other),
            };
            let module = syn::parse_str::<syn::Path>(&module).map_err(|_| {
                syn::Error::new(
                    proc_macro2::Span::call_site(),
                    format!("`{module}`, the module for `{platform}` in Cargo.toml, is not a path"),
                )
            })?;
            Ok((condition, parse_quote!(crate::#module)))
        })
        .collect()
}

fn parameters(method: &Method) -> Vec<TokenStream> {
    let parameter = |(name, ty): &(Ident, Type)| {
        let ty = rust_type(ty);
        quote!(#name: #ty)
    };
    method.arguments.iter().map(parameter).collect()
}

/// The arguments as they cross the boundary, the object first.
fn boundary(method: &Method, id: TokenStream) -> Vec<TokenStream> {
    let arguments = method.arguments.iter().map(|(name, ty)| match ty {
        Type::Bool => quote!(__m::Argument::Bool(#name)),
        Type::I32 | Type::I64 => quote!(__m::Argument::Integer(::std::convert::Into::into(#name))),
        Type::F32 | Type::F64 => quote!(__m::Argument::Number(::std::convert::Into::into(#name))),
        Type::Str => quote!(__m::Argument::Text(#name)),
        Type::Data(_) => quote!(__m::Argument::Case(__m::Case::position(&#name))),
        _ => unreachable!("the parser rejects other arguments"),
    });
    std::iter::once(quote!(__m::Argument::Object(#id)))
        .chain(arguments)
        .collect()
}

fn rust_type(ty: &Type) -> TokenStream {
    match ty {
        Type::Unit => quote!(()),
        Type::Bool => quote!(bool),
        Type::I32 => quote!(i32),
        Type::I64 => quote!(i64),
        Type::F32 => quote!(f32),
        Type::F64 => quote!(f64),
        Type::Str => quote!(&str),
        Type::String => quote!(::std::string::String),
        Type::Option(inner) => {
            let inner = rust_type(inner);
            quote!(::std::option::Option<#inner>)
        }
        Type::Data(name) => quote!(#name),
    }
}

/// Folds the parts at compile time, so that types are the ones the compiler resolved.
fn check_value(parts: &[Part]) -> TokenStream {
    let module = quote!(::whisker::__module);
    parts
        .iter()
        .fold(quote!(#module::HASH_START), |hash, part| match part {
            Part::Text(text) => quote!(#module::hash_text(#hash, #text)),
            Part::Type(ty) => {
                let ty = match ty {
                    Type::Str => quote!(str),
                    ty => rust_type(ty),
                };
                quote!(#module::hash_number(#hash, <#ty as #module::Shape>::CHECK))
            }
        })
}
