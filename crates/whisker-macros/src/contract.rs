//! `#[whisker::module]`, `#[whisker::methods]` and `#[whisker::data]`.

use proc_macro2::{Ident, TokenStream};
use quote::quote;
use syn::parse::{Parse, ParseStream};
use syn::{ItemFn, ItemStruct, ItemTrait, Result, TraitItem, parse_quote};
use whisker_macro_syntax::contract::{self, Method, Part, Type};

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
    let ItemStruct { attrs, vis, .. } = &item;
    Ok(quote! {
        #(#attrs)*
        #[derive(Clone, Copy)]
        #vis struct #name {
            __id: ::whisker::__module::Id,
        }
    })
}

pub(crate) fn data(item: ItemStruct) -> Result<TokenStream> {
    let data = contract::parse_data(&item)?;
    let name = &data.name;
    let check = check_value(&data.parts());
    let fields = data.fields.iter().map(|(field, _)| field);
    Ok(quote! {
        #item

        const _: () = {
            use ::whisker::__module as __m;

            impl __m::Shape for #name {
                const CHECK: u64 = #check;
            }

            impl __m::Field for #name {
                fn read(reader: &mut __m::Reader<'_>) -> Self {
                    Self { #(#fields: __m::Field::read(reader),)* }
                }
            }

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
    let new_boundary = boundary(new, quote!(__id));
    let create = contract::CREATE;

    let calls = methods.numbered().map(|(number, method)| {
        let documentation = documentation(method);
        let name = &method.name;
        let arguments = parameters(method);
        let names = method.arguments.iter().map(|(name, _)| name);
        let boundary = boundary(method, quote!(self.__id));
        let (output, function) = if method.fallible {
            let value = rust_type(&method.output);
            (
                quote!(-> ::std::result::Result<#value, __m::ModuleError>),
                quote!(call),
            )
        } else {
            (quote!(), quote!(run))
        };
        quote! {
            #(#documentation)*
            #visibility fn #name(&self, #(#arguments),*) #output {
                __m::#function(
                    self.__id,
                    #number,
                    &#boundary,
                    |__implementation: &::std::rc::Rc<dyn #trait_name>| {
                        __implementation.#name(#(#names),*)
                    },
                )
            }
        }
    });
    let calls = quote!(#(#calls)*);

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

    Ok(quote! {
        #item

        const _: () = {
            use ::whisker::__module as __m;

            type Constructor = ::std::rc::Rc<
                dyn Fn(
                    __m::ModuleContext<#object>,
                    #(#new_types),*
                ) -> ::std::result::Result<::std::rc::Rc<dyn #trait_name>, __m::ModuleError>,
            >;

            impl __m::Object for #object {
                const NAME: &'static str = ::std::concat!(
                    ::std::env!("CARGO_PKG_NAME"), ":", #object_name
                );
                const CHECK: u64 = #check;

                fn from_id(id: __m::Id) -> Self {
                    Self { __id: id }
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
                            Ok(implementation as ::std::rc::Rc<dyn #trait_name>)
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
                        |__id, __native| __native.call(#create, &#new_boundary),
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

fn parameters(method: &Method) -> Vec<TokenStream> {
    let parameter = |(name, ty): &(Ident, Type)| {
        let ty = rust_type(ty);
        quote!(#name: #ty)
    };
    method.arguments.iter().map(parameter).collect()
}

/// The arguments as they cross the boundary, the object first.
fn boundary(method: &Method, id: TokenStream) -> TokenStream {
    let arguments = method.arguments.iter().map(|(name, ty)| match ty {
        Type::Bool => quote!(__m::Argument::Bool(#name)),
        Type::Str => quote!(__m::Argument::Text(#name)),
        _ => unreachable!("the parser rejects other arguments"),
    });
    quote!([__m::Argument::Object(#id), #(#arguments),*])
}

fn rust_type(ty: &Type) -> TokenStream {
    match ty {
        Type::Unit => quote!(()),
        Type::Bool => quote!(bool),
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
