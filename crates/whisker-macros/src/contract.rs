//! `#[whisker::module]`, `#[whisker::view]`, `#[whisker::methods]`, `#[whisker::handlers]` and
//! `#[whisker::data]`.

use proc_macro2::{Ident, TokenStream};
use quote::{quote, quote_spanned};
use syn::ext::IdentExt;
use syn::parse::{Parse, ParseStream};
use syn::{Item, ItemFn, ItemImpl, ItemStruct, ItemTrait, Result, TraitItem, parse_quote};
use whisker_macro_syntax::contract::{
    self, Answer, Case, DataKind, Handler, Method, Methods, Part, Type, ViewArguments,
};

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

pub(crate) fn view(arguments: ViewArguments, item: ItemStruct) -> Result<TokenStream> {
    let has_children = arguments.has_children;
    let view = contract::parse_view(&item)?;
    let name = &view.name;
    let builder = builder_name(name);
    let ItemStruct {
        attrs, vis, fields, ..
    } = &item;
    let fields: Vec<_> = fields.iter().collect();
    let names: Vec<_> = fields.iter().map(|field| &field.ident).collect();
    let created = fields.iter().map(|field| {
        let (name, ty) = (&field.ident, &field.ty);
        quote!(#name: <#ty as __v::ViewField>::create())
    });
    let documentation = |event: &Ident| {
        let field = fields
            .iter()
            .find(|field| field.ident.as_ref() == Some(event));
        field.into_iter().flat_map(|field| &field.attrs)
    };

    let body = has_children.then(|| {
        quote! {
            #vis fn body(
                self,
                compose: impl ::std::ops::FnOnce(&mut ::whisker::ChildrenBuilder),
            ) -> Self {
                self.__placed.body(compose);
                self
            }
        }
    });

    let events: Vec<_> = view.events.iter().map(|(name, ..)| name).collect();
    let closures: Vec<_> = view
        .events
        .iter()
        .map(|(_, argument, answer)| {
            quote!(::std::option::Option<::std::rc::Rc<dyn Fn(#argument) -> #answer>>)
        })
        .collect();
    let setters = view.events.iter().map(|(name, argument, answer)| {
        let documentation = documentation(name);
        quote! {
            #(#documentation)*
            #vis fn #name(mut self, callback: impl Fn(#argument) -> #answer + 'static) -> Self {
                self.#name = ::std::option::Option::Some(::std::rc::Rc::new(callback));
                self
            }
        }
    });

    Ok(quote! {
        #(#attrs)*
        #[derive(Clone, Copy)]
        #vis struct #name {
            #(#fields,)*
            __link: ::whisker::__view::Link,
        }

        #[doc(hidden)]
        #vis struct #builder<__S> {
            __placed: ::whisker::__view::Placed<#name>,
            __props: <#name as ::whisker::__view::Declared>::Props,
            __state: ::std::marker::PhantomData<__S>,
            #(#events: #closures,)*
        }

        #[allow(dead_code)]
        impl #name {
            #[doc(hidden)]
            #vis fn builder() -> #builder<<Self as ::whisker::__view::Declared>::Missing> {
                #builder {
                    __placed: ::whisker::__view::Placed::create(),
                    __props: ::std::default::Default::default(),
                    __state: ::std::marker::PhantomData,
                    #(#events: ::std::option::Option::None,)*
                }
            }
        }

        #[allow(dead_code)]
        impl<__S> #builder<__S> {
            #(#setters)*

            #body

            /// Points a reference at this element.
            #vis fn element_ref(
                mut self,
                reference: impl ::whisker::__view::PointsAt<#name>,
            ) -> Self {
                self.__placed.point(reference);
                self
            }

            fn __with_state<__N>(self) -> #builder<__N> {
                #builder {
                    __placed: self.__placed,
                    __props: self.__props,
                    __state: ::std::marker::PhantomData,
                    #(#events: self.#events,)*
                }
            }

            fn __attach(
                mut self,
            ) -> (
                ::whisker::__view::Placed<#name>,
                <#name as ::whisker::__view::Declared>::Props,
            ) {
                let view = self.__placed.attach();
                #(view.#events.__set(self.#events);)*
                (self.__placed, self.__props)
            }
        }

        impl<__S> ::whisker::ElementBuilder for #builder<__S> {
            fn __element(&self) -> ::whisker::Element {
                self.__placed.element
            }
        }

        const _: () = {
            use ::whisker::__view as __v;

            impl __v::Named for #name {
                fn create() -> Self {
                    Self {
                        #(#created,)*
                        __link: __v::Link::create(),
                    }
                }
            }

            impl __v::View for #name {
                const HAS_CHILDREN: bool = #has_children;

                fn link(self) -> __v::Link {
                    self.__link
                }

                fn reset(self) {
                    #(__v::ViewField::reset(self.#names);)*
                }

                fn clear(self) {
                    #(__v::ViewField::clear(self.#names);)*
                }
            }
        };
    })
}

fn builder_name(view: &Ident) -> Ident {
    quote::format_ident!("{view}Builder")
}

pub(crate) fn handlers(item: ItemImpl) -> Result<TokenStream> {
    let handlers = contract::parse_handlers(&item)?;
    let object = &handlers.object;
    let object_name = object.to_string();
    let check = check_value(&handlers.parts());
    let has_windows_sources = contract::has_windows_sources(&cargo_toml());

    let mut declared = Vec::new();
    let mut sent = Vec::new();
    let mut received = Vec::new();
    let mut functions = Vec::new();
    let mut events = Vec::new();
    let mut received_without_self = Vec::new();
    for (number, handler) in (0u32..).zip(&handlers.handlers) {
        if !handler.has_self {
            let (function, call) = handler_without_self(object, number, handler);
            functions.push(function);
            received_without_self.push(call);
            continue;
        }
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
        let read = handler.arguments.iter().map(|(_, ty)| match ty {
            Type::Surface => quote!(reader.surface()),
            ty => {
                let ty = rust_type(ty);
                quote!(<#ty as __m::Field>::read(reader))
            }
        });
        let public = handler.arguments.iter().map(|(name, _)| name);
        // `returned` is what the author's function returns, and `answered` what a Rust Host gets.
        let (returned, answered, send, write) = match &handler.answer {
            Answer::Notification => (
                quote!(()),
                quote!(()),
                quote!(self.__notify(move |object| {
                    #function(object, #(#names),*);
                })),
                quote!(answer.is_some()),
            ),
            Answer::Done => (
                quote!(::whisker::Done),
                quote!(()),
                quote! {
                    self.__ask(move |object| #function(object, #(#names),*));
                },
                quote!(answer.is_some()),
            ),
            Answer::Value(ty) => {
                let ty = rust_type(ty);
                (
                    ty.clone(),
                    quote!(::std::option::Option<#ty>),
                    quote!(self.__ask(move |object| #function(object, #(#names),*))),
                    quote!(
                        answer
                            .map(|answer| __m::Field::write(&answer, bytes))
                            .is_some()
                    ),
                )
            }
            Answer::Future { .. } => unreachable!("the parser rejects `async` with `&self`"),
        };
        declared.push(quote!(fn #name(&self, #(#public: #types),*) -> #answered;));
        sent.push(quote! {
            fn #name(&self, #(#names: #types),*) -> #answered {
                #send
            }
        });
        received.push(quote! {
            #number => {
                let answer = #function(self, #(#read),*);
                #write
            }
        });
        let event = member_name(name);
        let mut position = 0usize..;
        let named = handler.arguments.iter().map(|(_, ty)| match ty {
            // Does not count, because C++ passes it on its own.
            Type::Surface => quote!(surface?.clone()),
            _ => {
                let position = position.next();
                quote!(arguments.named(#position)?)
            }
        });
        let is_answered = handler.answer != Answer::Notification;
        let answered = match &handler.answer {
            Answer::Value(_) => quote!(.map(|answer| __m::Field::to_value(&answer))),
            _ => quote!(.map(|_| ::whisker::__module::WhiskerValue::Null)),
        };
        events.push(quote! {
            __m::ViewEvent {
                name: #event,
                is_answered: #is_answered,
                #[allow(unused_variables)]
                run: |object, arguments, surface| #function(object, #(#named),*) #answered,
            }
        });
        // Hot Reload replaces the closure, and one that captures only a pointer-sized value is
        // not replaced, so the arguments are captured even when there are none.
        functions.push(quote! {
            fn #function(object: #object, #(#names: #types),*) -> ::std::option::Option<#returned> {
                let mut arguments = ::std::option::Option::Some((#(#names,)*));
                ::whisker::__hot::call(move || {
                    let (#(#names,)*) = arguments.take()?;
                    ::std::option::Option::Some(object.#name(#(#names),*))
                })
            }
        });
    }

    let events = has_windows_sources
        .then(|| quote!(const EVENTS: &'static [__m::ViewEvent<Self>] = &[#(#events),*];));
    let without_self = (!received_without_self.is_empty()).then(|| {
        quote! {
            // Only an app on Android, iOS or macOS can be asked to run one.
            #[allow(dead_code)]
            const WITHOUT_SELF: __m::ClassHandlers = __m::ClassHandlers {
                name: <#object as __m::Object>::NAME,
                check: <#object as __m::Object>::CHECK,
                #[allow(unused_variables)]
                call: |handler, reader, bytes| match handler {
                    #(#received_without_self)*
                    other => __m::unknown_handler(#object_name, other),
                },
            };

            #[cfg(not(target_arch = "wasm32"))]
            #[::whisker::runtime::__linked_elements::distributed_slice(__m::LINKED_HANDLERS)]
            #[linkme(crate = ::whisker::runtime::__linked_elements)]
            static LINKED_WITHOUT_SELF: __m::ClassHandlers = WITHOUT_SELF;
        }
    });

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
                #events
                type Calls = dyn Calls;

                fn calls(handlers: &__m::Handlers<Self>) -> &Self::Calls {
                    handlers
                }

                #[allow(unused_variables)]
                fn receive(
                    self,
                    handler: u32,
                    reader: &mut __m::Reader<'_>,
                    bytes: &mut ::std::vec::Vec<u8>,
                ) -> bool {
                    match handler {
                        #(#received)*
                        other => __m::unknown_handler(#object_name, other),
                    }
                }
            }

            #without_self
        };
    })
}

/// The function that calls a handler without `&self`, and its arm in `ClassHandlers::call`.
fn handler_without_self(
    object: &Ident,
    number: u32,
    handler: &Handler,
) -> (TokenStream, TokenStream) {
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
    let call = quote!(#object::#name(#(#names),*));
    let run = quote!(#function(#(<#types as __m::Field>::read(reader)),*));
    let (returned, call, arm) = match &handler.answer {
        Answer::Notification => (quote!(()), call, quote!(#run;)),
        Answer::Done => (quote!(::whisker::Done), call, quote!(#run;)),
        Answer::Value(ty) => (
            rust_type(ty),
            call,
            quote! {
                if let ::std::option::Option::Some(answer) = #run {
                    __m::Field::write(&answer, bytes);
                }
            },
        ),
        Answer::Future { value, error } => {
            let write = match value {
                Type::Unit => quote!(let () = value;),
                _ => quote!(__m::Field::write(&value, &mut bytes);),
            };
            let value = rust_type(value);
            let (output, write) = match error {
                None => (value, quote!(let value = answer; #write)),
                Some(error) => (
                    quote!(::std::result::Result<#value, #error>),
                    quote! {
                        __m::Field::write(&answer.is_ok(), &mut bytes);
                        match answer {
                            ::std::result::Result::Ok(value) => { #write }
                            ::std::result::Result::Err(error) => __m::Field::write(&error, &mut bytes),
                        }
                    },
                ),
            };
            let future = quote! {
                ::std::pin::Pin<::std::boxed::Box<dyn ::std::future::Future<Output = #output>>>
            };
            let arm = quote! {
                if let ::std::option::Option::Some(body) = #run {
                    return __m::Outcome::Running(::std::boxed::Box::pin(async move {
                        let answer = body.await;
                        let mut bytes = ::std::vec::Vec::new();
                        #write
                        bytes
                    }));
                }
            };
            (
                future.clone(),
                quote!(::std::boxed::Box::pin(#call) as #future),
                arm,
            )
        }
    };
    let function = quote! {
        #[allow(dead_code)]
        fn #function(#(#names: #types),*) -> ::std::option::Option<#returned> {
            let mut arguments = ::std::option::Option::Some((#(#names,)*));
            ::whisker::__hot::call(move || {
                let (#(#names,)*) = arguments.take()?;
                ::std::option::Option::Some(#call)
            })
        }
    };
    (function, quote!(#number => { #arm __m::Outcome::Finished }))
}

pub(crate) fn data(item: Item) -> Result<TokenStream> {
    let data = contract::parse_data(&item)?;
    let name = &data.name;
    let check = check_inside(Some(name), &data.parts());
    let packed = quote!(__m::packed_argument(self, packed));
    let (read, write, to_value, from_value, argument, case) = match &data.kind {
        DataKind::Struct(fields) => {
            let fields: Vec<_> = fields.iter().map(|(field, _)| field).collect();
            let names: Vec<_> = fields
                .iter()
                .map(|name| contract::camel_case(name))
                .collect();
            (
                quote!(Self { #(#fields: __m::Field::read(reader),)* }),
                quote!(#(__m::Field::write(&self.#fields, bytes);)*),
                quote!(__m::fields_value([#((#names, __m::Field::to_value(&self.#fields)),)*])),
                quote!(::std::option::Option::Some(Self {
                    #(#fields: __m::field_from_value(value, #names)?,)*
                })),
                packed,
                quote!(),
            )
        }
        DataKind::Enum(cases) => {
            let positions: Vec<_> = (0..cases.len() as u32).collect();
            let names: Vec<_> = cases.iter().map(contract::case_name).collect();
            (
                quote!(match reader.position() {
                    #(#positions => Self::#cases,)*
                    other => __m::unknown_case(::std::stringify!(#name), other),
                }),
                quote!(bytes.extend(__m::Case::position(self).to_le_bytes());),
                quote!(__m::case_name_value(match self {
                    #(Self::#cases => #names,)*
                })),
                quote!(match __m::case_name(value)? {
                    #(#names => ::std::option::Option::Some(Self::#cases),)*
                    _ => ::std::option::Option::None,
                }),
                quote!(__m::Argument::Case(__m::Case::position(self))),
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
        DataKind::Cases(cases) => {
            let read = cases.iter().zip(0u32..).map(|(case, position)| {
                let values = case.fields.iter().map(|_| quote!(__m::Field::read(reader)));
                let made = made_case(case, values);
                quote!(#position => #made)
            });
            let write = cases.iter().zip(0u32..).map(|(case, position)| {
                let (pattern, values) = bound_case(case);
                quote!(#pattern => {
                    bytes.extend(#position.to_le_bytes());
                    #(__m::Field::write(#values, bytes);)*
                })
            });
            let to_value = cases.iter().map(|case| {
                let (pattern, values) = bound_case(case);
                let case_name = contract::case_name(&case.name);
                let names = case
                    .fields
                    .iter()
                    .map(|(name, _)| contract::camel_case(name));
                quote!(#pattern => __m::fields_value([
                    ("type", __m::case_name_value(#case_name)),
                    #((#names, __m::Field::to_value(#values)),)*
                ]))
            });
            let from_value = cases.iter().map(|case| {
                let case_name = contract::case_name(&case.name);
                let names = case
                    .fields
                    .iter()
                    .map(|(name, _)| contract::camel_case(name));
                let made = made_case(
                    case,
                    names.map(|name| quote!(__m::field_from_value(value, #name)?)),
                );
                quote!(#case_name => ::std::option::Option::Some(#made))
            });
            (
                quote!(match reader.position() {
                    #(#read,)*
                    other => __m::unknown_case(::std::stringify!(#name), other),
                }),
                quote!(match self { #(#write)* }),
                quote!(match self { #(#to_value,)* }),
                quote!(match __m::case_type(value)? {
                    #(#from_value,)*
                    _ => ::std::option::Option::None,
                }),
                packed,
                quote!(),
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

                #[allow(unused_variables)]
                fn write(&self, bytes: &mut ::std::vec::Vec<u8>) {
                    #write
                }

                fn to_value(&self) -> ::whisker::__module::WhiskerValue {
                    #to_value
                }

                #[allow(unused_variables)]
                fn from_value(value: &::whisker::__module::WhiskerValue) -> ::std::option::Option<Self> {
                    #from_value
                }
            }

            impl __m::Argued for #name {
                #[allow(unused_variables)]
                fn argument<'a>(
                    &self,
                    packed: &'a mut ::std::vec::Vec<u8>,
                ) -> __m::Argument<'a> {
                    #argument
                }
            }

            #case

            impl __m::Returned for #name {
                fn from_answer(answer: __m::Answer) -> Self {
                    __m::Field::unpack(&answer.bytes)
                }
            }
        };
    })
}

/// `Self::Moved { x: …, y: … }`, as an expression or a pattern.
fn made_case(case: &Case, values: impl Iterator<Item = TokenStream>) -> TokenStream {
    let name = &case.name;
    let fields = case.fields.iter().map(|(name, _)| name);
    match () {
        () if case.fields.is_empty() => quote!(Self::#name),
        () if case.is_tuple => quote!(Self::#name(#(#values),*)),
        () => quote!(Self::#name { #(#fields: #values),* }),
    }
}

/// The pattern of a case, and the names it gives the values.
fn bound_case(case: &Case) -> (TokenStream, Vec<Ident>) {
    let names: Vec<_> = (0..case.fields.len())
        .map(|index| quote::format_ident!("v{index}"))
        .collect();
    let pattern = made_case(case, names.iter().map(|name| quote!(#name)));
    (pattern, names)
}

/// The type of `E` in the `Result` of a method.
fn error_type(method: &Method) -> TokenStream {
    match &method.error {
        Some(error) => quote!(#error),
        None => quote!(__m::ModuleError),
    }
}

pub(crate) fn methods(object: Ident, mut item: ItemTrait) -> Result<TokenStream> {
    let methods = contract::parse_methods(object, &item)?;
    let Some(new) = &methods.constructor else {
        let cargo_toml = cargo_toml();
        return view_methods(
            &methods,
            item,
            &linked_hosts(&cargo_toml)?,
            contract::has_windows_sources(&cargo_toml),
        );
    };
    let object = &methods.object;
    let trait_name = &methods.trait_name;
    let visibility = item.vis.clone();
    let identity = identity(&methods);

    let linked = linked_hosts(&cargo_toml())?.into_iter().map(|host| {
        let RustHost {
            condition, module, ..
        } = host;
        quote! {
            #[cfg(#condition)]
            return ::std::option::Option::Some(
                <#object as __m::Hosts<#module::#object>>::constructor(
                    ::std::rc::Rc::new(|_, _| {}),
                ),
            );
        }
    });
    let linked = linked_function(linked);

    let documentation = |method: &Method| documentation(&item, &method.name);

    let new_documentation = documentation(new);
    let new_arguments = parameters(new);
    let new_names: Vec<_> = new.arguments.iter().map(|(name, _)| name).collect();
    let new_types: Vec<_> = new.arguments.iter().map(|(_, ty)| rust_type(ty)).collect();
    let mut new_crossing = boundary(new, quote!(__id));
    new_crossing.push(quote!(__m::Argument::Window));
    let create = contract::CREATE;
    let error = error_type(new);

    let calls = methods.numbered().map(|(number, method)| {
        let documentation = documentation(method);
        let name = &method.name;
        let arguments = parameters(method);
        let value = rust_type(&method.output);
        let error = error_type(method);
        let mut crossing = boundary(method, quote!(self.__id));
        if method.is_async {
            crossing.push(quote!(__m::Argument::Call(0)));
            let owned = method.arguments.iter().map(|(name, ty)| match ty {
                Type::Str => quote!(::std::string::String::from(#name)),
                Type::Bytes => quote!(<[u8]>::to_vec(#name)),
                ty if is_optional_text(ty) => quote!(#name.map(::std::string::String::from)),
                _ => quote!(#name),
            });
            return quote! {
                #(#documentation)*
                #visibility async fn #name(&self, #(#arguments),*)
                    -> ::std::result::Result<#value, #error>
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
                quote!(-> ::std::result::Result<#value, #error>),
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
            let error = error_type(method);
            if !method.is_async {
                let arguments = parameters(method);
                let output = method
                    .fallible
                    .then(|| quote!(-> ::std::result::Result<#value, #error>));
                let signature = quote!(fn #name(&self, #(#arguments),*) #output);
                return (
                    quote!(#signature;),
                    quote!(#signature { <__H as #trait_name>::#name(self, #(#names),*) }),
                );
            }
            let arguments = method.arguments.iter().map(|(name, ty)| match ty {
                Type::Str => quote!(#name: ::std::string::String),
                Type::Bytes => quote!(#name: ::std::vec::Vec<u8>),
                ty if is_optional_text(ty) => {
                    quote!(#name: ::std::option::Option<::std::string::String>)
                }
                ty => {
                    let ty = rust_type(ty);
                    quote!(#name: #ty)
                }
            });
            let signature = quote! {
                fn #name(self: ::std::rc::Rc<Self>, #(#arguments),*) -> __m::HostFuture<#value, #error>
            };
            let passed = method.arguments.iter().map(|(name, ty)| match ty {
                Type::Str | Type::Bytes => quote!(&#name),
                ty if is_optional_text(ty) => quote!(#name.as_deref()),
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
                ) -> ::std::result::Result<::std::rc::Rc<dyn Calls>, #error>,
            >;

            impl __m::Object for #object {
                #identity

                #linked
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
                    -> ::std::result::Result<Self, #error>
                {
                    __m::create(|__creator| match __creator {
                        __m::Creator::Native(__id, __native) => __native
                            .call(#create, &[#(#new_crossing),*])
                            .map(|_| ::std::option::Option::None)
                            .map_err(__m::Failure::from_thrown),
                        __m::Creator::Rust(__constructor, __context) => {
                            let __constructor = __constructor
                                .downcast_ref::<Constructor>()
                                .expect("the constructor has the type this macro gave it");
                            let implementation = __constructor(__context, #(#new_names),*)?;
                            Ok(::std::option::Option::Some(::std::rc::Rc::new(implementation)
                                as ::std::rc::Rc<dyn ::std::any::Any>))
                        }
                    })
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

/// The constants of `Object`.
fn identity(methods: &Methods) -> TokenStream {
    let object = &methods.object;
    let object_name = object.to_string();
    let check = check_value(&methods.parts());
    quote! {
        const NAME: &'static str = ::std::concat!(
            ::std::env!("CARGO_PKG_NAME"), ":", #object_name
        );
        const CHECK: u64 = __m::object_check(#check, &<Self as __m::Object>::HANDLERS);
        const HANDLERS: ::std::option::Option<__m::HandlerTable<Self>> = {
            #[allow(unused_imports)]
            use __m::NotHandled as _;
            __m::Probe::<#object>::HANDLERS
        };
    }
}

fn documentation(item: &ItemTrait, name: &Ident) -> Vec<syn::Attribute> {
    let source = item.items.iter().find_map(|item| match item {
        TraitItem::Fn(function) if function.sig.ident == *name => Some(function),
        _ => None,
    });
    let attributes = source
        .expect("the method came from this trait")
        .attrs
        .iter();
    attributes
        .filter(|it| !it.path().is_ident("prop") && !contract::is_measure(it))
        .cloned()
        .collect()
}

/// A trait without `new`, which declares the props and operations of a View.
fn view_methods(
    methods: &Methods,
    mut item: ItemTrait,
    hosts: &[RustHost],
    has_cpp_view: bool,
) -> Result<TokenStream> {
    let is_async = methods.methods.iter().find(|method| method.is_async);
    if let Some(method) = is_async.filter(|_| has_cpp_view) {
        return Err(syn::Error::new_spanned(
            &method.name,
            "a View in a crate with C++ for Windows cannot have an `async` operation",
        ));
    }
    let linked = linked_function(hosts.iter().map(|host| linked_view(methods, host)));
    let object = &methods.object;
    let without_children = |condition: Option<TokenStream>, span, message: String| {
        quote_spanned! {span=>
            #condition
            const _: () = ::std::assert!(
                !<#object as ::whisker::__view::View>::HAS_CHILDREN,
                #message
            );
        }
    };
    let sized_by_host = methods.measure.as_ref().map(|measure| {
        let message = format!(
            "the size of `{object}` comes from its children, so it cannot have `#[measure]`"
        );
        without_children(None, measure.name.span(), message)
    });
    let host_in_cpp = has_cpp_view.then(|| {
        let message = format!("`{object}` has `children`, which a View in C++ cannot have yet");
        let condition = quote!(#[cfg(target_os = "windows")]);
        without_children(Some(condition), object.span(), message)
    });
    let builder = builder_name(object);
    let trait_name = &methods.trait_name;
    let visibility = item.vis.clone();
    let identity = identity(methods);

    let operations = methods
        .numbered()
        .filter(|(_, method)| method.prop.is_none());
    let operations = operations.map(|(number, method)| {
        let documentation = documentation(&item, &method.name);
        let name = &method.name;
        let arguments = parameters(method);
        let values: Vec<_> = method
            .arguments
            .iter()
            .map(|(name, ty)| match ty {
                Type::Str | Type::Bytes => sent_value(ty, quote!(#name), has_cpp_view),
                _ => sent_value(ty, quote!(&#name), has_cpp_view),
            })
            .collect();
        if method.is_async {
            let output = rust_type(&method.output);
            let error = error_type(method);
            let value = match &values[..] {
                [] => quote!(::whisker::__module::WhiskerValue::Int(__call)),
                values => quote!(::whisker::__module::WhiskerValue::Array(
                    ::std::vec![#(#values,)* ::whisker::__module::WhiskerValue::Int(__call)]
                )),
            };
            return quote! {
                #(#documentation)*
                #visibility async fn #name(&self, #(#arguments),*)
                    -> ::std::result::Result<#output, #error>
                {
                    self.__link.wait(#number, |__call| #value).await
                }
            };
        }
        let value = match &values[..] {
            [] => quote!(::whisker::__module::WhiskerValue::Null),
            [value] => value.clone(),
            values => quote!(::whisker::__module::WhiskerValue::Array(
                ::std::vec![#(#values),*]
            )),
        };
        quote! {
            #(#documentation)*
            #visibility fn #name(&self, #(#arguments),*) {
                self.__link.run(#number, || #value);
            }
        }
    });
    let operations = quote!(#(#operations)*);

    let props: Vec<_> = methods
        .numbered()
        .filter_map(|(number, method)| {
            let prop = method.prop.as_ref().filter(|prop| !prop.is_style)?;
            let (_, ty) = &method.arguments[0];
            let stored = match ty {
                Type::Str => quote!(::std::string::String),
                Type::Bytes => quote!(::std::vec::Vec<u8>),
                ty => rust_type(ty),
            };
            Some((number, method, prop, ty, stored))
        })
        .collect();
    let measure = methods.measure.as_ref();
    let content = measure
        .and_then(|measure| measure.content.as_ref())
        .map(|(name, ty)| (name, rust_type(ty)));
    let content_name = content.iter().map(|(name, _)| *name);
    let names: Vec<_> = props
        .iter()
        .map(|(_, _, prop, ..)| &prop.name)
        .chain(content_name.clone())
        .collect();
    let stored: Vec<_> = props
        .iter()
        .map(|(.., stored)| stored)
        .chain(content.iter().map(|(_, stored)| stored))
        .collect();

    let required: Vec<_> = props
        .iter()
        .filter(|(_, _, prop, ..)| prop.default.is_none())
        .map(|(_, _, prop, ..)| &prop.name)
        .chain(content_name)
        .collect();
    let states: Vec<_> = (0..required.len())
        .map(|index| quote::format_ident!("__S{index}"))
        .collect();
    let missing = required.iter().map(|_| quote!(__v::Missing));
    let is_set: Vec<_> = (0..required.len())
        .map(|index| quote::format_ident!("IsSet{index}"))
        .collect();
    let messages = required
        .iter()
        .map(|name| format!("`{object}` needs `{}`", name.unraw()));

    let setters = props.iter().map(|(_, method, prop, _, stored)| {
        (documentation(&item, &method.name), &prop.name, stored)
    });
    let content_setter = measure.zip(content.as_ref());
    let content_setter = content_setter
        .map(|(measure, (name, stored))| (documentation(&item, &measure.name), *name, stored));
    let setters = setters
        .chain(content_setter)
        .map(|(documentation, name, stored)| {
            let position = required.iter().position(|required| *required == name);
            let after = states.iter().enumerate().map(|(index, state)| {
                if Some(index) == position {
                    quote!(__v::Present)
                } else {
                    quote!(#state)
                }
            });
            quote! {
                #(#documentation)*
                #visibility fn #name(
                    mut self,
                    value: impl ::std::convert::Into<::whisker::Signal<#stored>>,
                ) -> #builder<(#(#after,)*)> {
                    self.__props.#name = ::std::option::Option::Some(value.into());
                    self.__with_state()
                }
            }
        });
    let setters = quote!(#(#setters)*);

    let sent = props.iter().map(|(number, _, prop, ty, stored)| {
        let name = &prop.name;
        let value = match &prop.default {
            Some(default) => quote! {
                props.#name.unwrap_or_else(
                    || ::std::convert::Into::<::whisker::Signal<#stored>>::into(#default)
                )
            },
            None => quote!(props.#name.expect("the type of the builder has it")),
        };
        let to_value = sent_value(ty, quote!(value), has_cpp_view);
        quote!(placed.prop(#number, #value, |value| #to_value);)
    });
    let content_sent = content.iter().map(
        |(name, _)| quote!(placed.content(props.#name.expect("the type of the builder has it"));),
    );
    let sent = quote!(#(#sent)* #(#content_sent)*);

    let (cpp_members, cpp_element) = has_cpp_view
        .then(|| {
            let props = methods.numbered().filter_map(|(number, method)| {
                let prop = method.prop.as_ref()?;
                Some(cpp_member(
                    number,
                    &prop.name,
                    value_kind(&method.arguments[0].1),
                ))
            });
            let operations = methods.numbered().filter_map(|(number, method)| {
                let kind = match &method.arguments[..] {
                    _ if method.prop.is_some() => return None,
                    [] => "Null",
                    [(_, ty)] => value_kind(ty),
                    _ => "Array",
                };
                Some(cpp_member(number, &method.name, kind))
            });
            cpp_view(object, props, operations)
        })
        .unzip();

    let view_style = |name: &Ident| {
        let style = Ident::new(&contract::pascal_case(name), name.span());
        quote!(__m::ViewStyle::#style)
    };
    let styles = methods.numbered().filter_map(|(number, method)| {
        let prop = method.prop.as_ref().filter(|prop| prop.is_style)?;
        let style = view_style(&prop.name);
        Some(quote!((#style, #number)))
    });
    let styles = quote!(&[#(#styles),*]);
    let measured = match measure {
        Some(measure) => {
            let content = match &measure.content {
                Some((name, _)) => {
                    let name = member_name(name);
                    quote!(::std::option::Option::Some(#name))
                }
                None => quote!(::std::option::Option::None),
            };
            let styles = measure.styles.iter().map(|(name, _)| view_style(name));
            quote!(::std::option::Option::Some(__m::Measured {
                content: #content,
                styles: &[#(#styles),*],
            }))
        }
        None => quote!(::std::option::Option::None),
    };
    let rust_measure = rust_measure(methods, quote!(__H));

    let received = methods.numbered().map(|(number, method)| {
        let name = &method.name;
        if method.prop.as_ref().is_some_and(|prop| prop.is_style) {
            let read = read_style(&method.arguments[0].1, 0);
            return quote!(#number => <__H as #trait_name>::#name(&self.0, #read));
        }
        let read = method.arguments.iter().enumerate().map(|(index, (_, ty))| {
            let ty_name = rust_type(ty);
            match ty {
                Type::Bool => quote!(arguments.bool(#index)),
                Type::I32 | Type::I64 => quote!(arguments.integer(#index) as #ty_name),
                Type::F32 | Type::F64 => quote!(arguments.number(#index) as #ty_name),
                Type::Str => quote!(arguments.text(#index)),
                Type::Bytes => quote!(arguments.bytes(#index)),
                Type::Data(_) => quote!(arguments.case(#index)),
                Type::List(_) | Type::Map(_) => quote!(arguments.collection(#index)),
                _ => unreachable!("the parser rejects other arguments"),
            }
        });
        if !method.is_async {
            return quote!(#number => <__H as #trait_name>::#name(&self.0, #(#read),*));
        }
        let names: Vec<_> = method.arguments.iter().map(|(name, _)| name).collect();
        let owned = method
            .arguments
            .iter()
            .zip(read)
            .map(|((_, ty), read)| match ty {
                Type::Str => quote!(::std::string::String::from(#read)),
                Type::Bytes => quote!(<[u8]>::to_vec(#read)),
                _ => read,
            });
        let types = method.arguments.iter().map(|(_, ty)| match ty {
            Type::Str => quote!(::std::string::String),
            Type::Bytes => quote!(::std::vec::Vec<u8>),
            ty => rust_type(ty),
        });
        let passed = method.arguments.iter().map(|(name, ty)| match ty {
            Type::Str | Type::Bytes => quote!(&#name),
            _ => quote!(#name),
        });
        let output = rust_type(&method.output);
        let error = error_type(method);
        let last = names.len();
        quote! {
            #number => {
                #(let #names: #types = #owned;)*
                let __number = arguments.integer(#last);
                let __host = ::std::rc::Rc::clone(&self.0);
                let __body: __m::HostFuture<#output, #error> = ::std::boxed::Box::pin(async move {
                    <__H as #trait_name>::#name(&*__host, #(#passed),*).await
                });
                __m::start_view_call(__number, __body)
            }
        }
    });
    let received = quote!(#(#received,)*);

    for trait_item in &mut item.items {
        if let TraitItem::Fn(function) = trait_item {
            function.attrs.retain(|attribute| {
                !attribute.path().is_ident("prop") && !contract::is_measure(attribute)
            });
            for argument in &mut function.sig.inputs {
                if let syn::FnArg::Typed(argument) = argument {
                    argument.attrs.retain(|it| !it.path().is_ident("prop"));
                }
            }
        }
    }
    item.items.insert(
        0,
        parse_quote! {
            /// Called when Whisker places the View. `context.handlers` calls its handlers.
            fn new(context: ::whisker::ViewContext<#object>) -> Self
            where
                Self: ::std::marker::Sized;
        },
    );
    item.items.push(parse_quote! {
        /// Called after all props of one frame.
        fn props_applied(&self) {}
    });

    let allow = methods
        .numbered()
        .any(|(_, method)| method.is_async)
        .then(|| quote!(#[allow(async_fn_in_trait)]));

    Ok(quote! {
        #allow
        #item

        const _: () = {
            use ::whisker::__module as __m;
            use ::whisker::__view as __v;

            #sized_by_host

            #host_in_cpp

            impl __m::Object for #object {
                #identity

                #linked
            }

            #[derive(Default)]
            pub struct Props {
                #(#names: ::std::option::Option<::whisker::Signal<#stored>>,)*
            }

            #[allow(private_interfaces)]
            impl __v::Declared for #object {
                type Props = Props;
                type Missing = (#(#missing,)*);
                const STYLES: __m::ViewStyles = #styles;
                const MEASURED: ::std::option::Option<__m::Measured> = #measured;
                #cpp_members
            }

            #cpp_element

            #(
                #[diagnostic::on_unimplemented(
                    message = #messages,
                    label = "this prop is required"
                )]
                pub trait #is_set {}
                impl #is_set for __v::Present {}
            )*

            #[allow(dead_code)]
            impl<#(#states),*> #builder<(#(#states,)*)> {
                #setters

                #visibility fn build(self) -> ::whisker::Element
                where
                    #(#states: #is_set,)*
                {
                    #[allow(unused_variables)]
                    let (placed, props) = self.__attach();
                    #sent
                    placed.finish()
                }
            }

            struct Host<__H>(::std::rc::Rc<__H>);

            impl<__H: #trait_name + 'static> __m::ViewHost for Host<__H> {
                #[allow(unused_variables)]
                fn run(&self, member: u32, arguments: &__m::Arguments<'_>) {
                    match member {
                        #received
                        _ => {}
                    }
                }

                fn props_applied(&self) {
                    <__H as #trait_name>::props_applied(&self.0)
                }
            }

            impl<__H: #trait_name + 'static> __m::Hosts<__H> for #object {
                fn constructor(
                    created: __m::Created<__H>,
                ) -> ::std::rc::Rc<dyn ::std::any::Any> {
                    __m::view_constructor(move |id| {
                        let host = ::std::rc::Rc::new(
                            <__H as #trait_name>::new(__m::view_context(id))
                        );
                        created(id, &host);
                        (::std::rc::Rc::new(Host(host)), ::std::option::Option::None)
                    }, #rust_measure)
                }
            }

            #[allow(dead_code)]
            impl #object {
                #operations
            }
        };
    })
}

/// The constants and the item of a View written in C++. The Windows Host finds an element, its
/// props and its operations by name.
fn cpp_view(
    object: &Ident,
    props: impl Iterator<Item = TokenStream>,
    operations: impl Iterator<Item = TokenStream>,
) -> (TokenStream, TokenStream) {
    let constant = quote! {
        #[cfg(target_os = "windows")]
        const CPP: ::std::option::Option<__v::CppMembers> =
            ::std::option::Option::Some(__v::CppMembers {
                props: &[#(#props),*],
                operations: &[#(#operations),*],
            });
    };
    let element = quote! {
        #[cfg(target_os = "windows")]
        #[::whisker::runtime::__linked_elements::distributed_slice(
            ::whisker::runtime::__linked_elements::LINKED_ELEMENT_PROVIDERS
        )]
        #[linkme(crate = ::whisker::runtime::__linked_elements)]
        static CPP_ELEMENT: fn() -> ::whisker::ElementProviderMetadata =
            __v::cpp_element::<#object>;
    };
    (constant, element)
}

fn cpp_member(number: u32, name: &Ident, kind: &str) -> TokenStream {
    let name = member_name(name);
    let kind = quote::format_ident!("{kind}");
    quote!((#number, #name, ::whisker::ElementValueKind::#kind))
}

/// The `ElementValueKind` of an argument.
fn value_kind(ty: &Type) -> &'static str {
    match ty {
        Type::Option(inner) => value_kind(inner),
        Type::Bool => "Bool",
        Type::I32 | Type::I64 | Type::Color => "Int",
        Type::F32 | Type::F64 => "Float",
        Type::Str | Type::Data(_) => "String",
        Type::List(_) => "Array",
        Type::Map(_) => "Map",
        Type::Bytes => "Bytes",
        _ => unreachable!("the parser rejects other arguments"),
    }
}

/// The name of a prop, an operation or a handler in C++.
fn member_name(name: &Ident) -> String {
    name.unraw().to_string().replace('_', "-")
}

/// What a View receives for an argument. C++ gets names where others get packed data.
fn sent_value(ty: &Type, value: TokenStream, has_cpp_view: bool) -> TokenStream {
    let packed = to_value(ty, value.clone());
    let named = match ty {
        _ if !has_cpp_view => return packed,
        Type::Data(_) | Type::List(_) | Type::Map(_) => {
            quote!(::whisker::__module::Field::to_value(#value))
        }
        _ => return packed,
    };
    quote! {{
        #[cfg(target_os = "windows")]
        { #named }
        #[cfg(not(target_os = "windows"))]
        { #packed }
    }}
}

/// The value a frame carries for an argument. `value` is a reference.
fn to_value(ty: &Type, value: TokenStream) -> TokenStream {
    match ty {
        Type::Data(_) => quote!(::whisker::__module::case_value(#value)),
        Type::List(_) | Type::Map(_) => quote!(::whisker::__module::collection_value(#value)),
        Type::Bytes => quote!(<[u8] as ::whisker::__module::Passed>::to_value(#value)),
        _ => quote!(::whisker::__module::Passed::to_value(#value)),
    }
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

/// The Cargo.toml of the crate being compiled.
fn cargo_toml() -> String {
    std::env::var_os("CARGO_MANIFEST_DIR")
        .and_then(|directory| {
            std::fs::read_to_string(std::path::Path::new(&directory).join("Cargo.toml")).ok()
        })
        .unwrap_or_default()
}

/// The `module = "…"` entries of the crate being compiled, with the target each one is for.
fn linked_hosts(cargo_toml: &str) -> Result<Vec<RustHost>> {
    contract::rust_modules(cargo_toml)
        .into_iter()
        .map(|(platform, contract::RustModule { module, feature })| {
            let mut condition = match platform.as_str() {
                "web" => quote!(target_arch = "wasm32"),
                other => quote!(target_os = #other),
            };
            if let Some(feature) = feature {
                condition = quote!(all(#condition, feature = #feature));
            }
            let module = syn::parse_str::<syn::Path>(&module).map_err(|_| {
                syn::Error::new(
                    proc_macro2::Span::call_site(),
                    format!("`{module}`, the module for `{platform}` in Cargo.toml, is not a path"),
                )
            })?;
            Ok(RustHost {
                platform,
                condition,
                module: parse_quote!(crate::#module),
            })
        })
        .collect()
}

/// A Rust module that Cargo.toml names as the implementation for one platform.
struct RustHost {
    platform: String,
    condition: TokenStream,
    module: syn::Path,
}

fn linked_function(linked: impl Iterator<Item = TokenStream>) -> TokenStream {
    quote! {
        #[allow(unreachable_code)]
        fn linked() -> ::std::option::Option<::std::rc::Rc<dyn ::std::any::Any>> {
            // Cargo does not rebuild a crate when only its metadata changes.
            const _: &[u8] = ::std::include_bytes!(::std::concat!(
                ::std::env!("CARGO_MANIFEST_DIR"), "/Cargo.toml"
            ));
            #(#linked)*
            ::std::option::Option::None
        }
    }
}

/// The constructor of a View's implementation in Rust, which has to give this platform's Host
/// something to place in the element.
fn linked_view(methods: &Methods, host: &RustHost) -> TokenStream {
    let RustHost {
        platform,
        condition,
        module,
    } = host;
    let (object, trait_name) = (&methods.object, &methods.trait_name);
    if platform != "linux" {
        let message =
            format!("`{object}` is a View, and only Linux can have a View written in Rust");
        return quote! {
            #[cfg(#condition)]
            ::std::compile_error!(#message);
        };
    }
    let measure = rust_measure(methods, quote!(#module::#object));
    let message =
        format!("`{object}` has `children`, which a View written in Rust cannot have yet");
    quote! {
        #[cfg(#condition)]
        const _: () = ::std::assert!(
            !<#object as ::whisker::__view::View>::HAS_CHILDREN,
            #message
        );
        #[cfg(#condition)]
        return ::std::option::Option::Some(__m::view_constructor(|id| {
            let host = ::std::rc::Rc::new(
                <#module::#object as #trait_name>::new(__m::view_context(id))
            );
            let view: ::std::rc::Rc<dyn ::whisker_linux::LinuxView> =
                ::std::rc::Rc::clone(&host) as _;
            (
                ::std::rc::Rc::new(Host(host)),
                ::std::option::Option::Some(::std::rc::Rc::new(view)),
            )
        }, #measure));
    }
}

/// The `#[measure]` of `host` as the runtime calls it. Argument 0 is the scale factor.
fn rust_measure(methods: &Methods, host: TokenStream) -> TokenStream {
    let Some(measure) = &methods.measure else {
        return quote!(::std::option::Option::None);
    };
    let (trait_name, name) = (&methods.trait_name, &measure.name);
    let content = measure.content.iter().map(|_| quote!(arguments.packed(1)));
    let first = 1 + measure.content.iter().len();
    let styles = (first..).zip(&measure.styles);
    let styles = styles.map(|(index, (_, ty))| read_style(ty, index));
    let values = content.chain(styles);
    quote! {
        ::std::option::Option::Some(|arguments, space| {
            <#host as #trait_name>::#name(#(#values,)* space)
        })
    }
}

fn read_style(ty: &Type, index: usize) -> TokenStream {
    match ty {
        Type::Color => quote!(__v::color(arguments.integer(#index))),
        Type::F64 => quote!(arguments.number(#index)),
        Type::I32 => quote!(arguments.integer(#index) as i32),
        Type::Data(_) => quote!(__v::style_case(arguments.integer(#index))),
        Type::Option(inner) if **inner == Type::Str => {
            quote!(arguments.optional::<::std::string::String>(#index).as_deref())
        }
        _ => quote!(arguments.optional(#index)),
    }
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
        // An `async` method runs after the call, so the Host gets a copy.
        Type::Bytes if method.is_async => quote!(__m::Argument::Bytes(#name)),
        Type::Bytes => quote!(__m::Argument::Borrowed(#name)),
        Type::Data(_) => quote!(__m::Argued::argument(&#name, &mut ::std::vec::Vec::new())),
        ty if is_optional_text(ty) => {
            quote!(__m::Argument::Bytes(&__m::pack_optional_text(#name)))
        }
        Type::Option(_) | Type::List(_) | Type::Map(_) => {
            quote!(__m::Argument::Bytes(&__m::Field::pack(&#name)))
        }
        _ => unreachable!("the parser rejects other arguments"),
    });
    std::iter::once(quote!(__m::Argument::Object(#id)))
        .chain(arguments)
        .collect()
}

/// `Option<&str>`
fn is_optional_text(ty: &Type) -> bool {
    matches!(ty, Type::Option(inner) if **inner == Type::Str)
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
        Type::Bytes => quote!(&[u8]),
        Type::OwnedBytes => quote!(::std::vec::Vec<u8>),
        Type::String => quote!(::std::string::String),
        Type::Option(inner) => {
            let inner = rust_type(inner);
            quote!(::std::option::Option<#inner>)
        }
        Type::List(inner) => {
            let inner = rust_type(inner);
            quote!(::std::vec::Vec<#inner>)
        }
        Type::Map(inner) => {
            let inner = rust_type(inner);
            quote!(::std::collections::BTreeMap<::std::string::String, #inner>)
        }
        Type::Color => quote!(::whisker::css::Color),
        Type::Surface => quote!(::whisker::NativeSurface),
        Type::Data(name) => quote!(#name),
    }
}

/// Folds the parts at compile time, so that types are the ones the compiler resolved.
fn check_value(parts: &[Part]) -> TokenStream {
    check_inside(None, parts)
}

/// `outer` is the data that has `parts`, whose own check value cannot be a part of itself.
fn check_inside(outer: Option<&Ident>, parts: &[Part]) -> TokenStream {
    let module = quote!(::whisker::__module);
    parts
        .iter()
        .fold(quote!(#module::HASH_START), |hash, part| match part {
            Part::Text(text) => quote!(#module::hash_text(#hash, #text)),
            Part::Type(ty) => {
                let check = type_check(outer, ty);
                quote!(#module::hash_number(#hash, #check))
            }
        })
}

fn type_check(outer: Option<&Ident>, ty: &Type) -> TokenStream {
    let module = quote!(::whisker::__module);
    let around = |name: &str, inner: &Type| {
        let inner = type_check(outer, inner);
        quote!(#module::hash_number(#module::hash_text(#module::HASH_START, #name), #inner))
    };
    let ty = match ty {
        Type::Data(name) if Some(name) == outer => {
            let itself = contract::ITSELF;
            return quote!(#module::hash_text(#module::HASH_START, #itself));
        }
        Type::Option(inner) => return around("Option", inner),
        Type::List(inner) => return around("Vec", inner),
        Type::Map(inner) => return around("BTreeMap", inner),
        Type::Str => quote!(str),
        Type::Bytes => quote!([u8]),
        ty => rust_type(ty),
    };
    quote!(<#ty as #module::Shape>::CHECK)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(operation: &str, has_cpp_view: bool) -> Result<String> {
        let source =
            format!("trait VideoSpec {{ #[prop] fn set_src(&self, src: &str); {operation} }}");
        let item: ItemTrait = syn::parse_str(&source)?;
        let methods = contract::parse_methods(parse_quote!(Video), &item)?;
        view_methods(&methods, item, &[], has_cpp_view).map(|tokens| tokens.to_string())
    }

    #[test]
    fn a_view_in_cpp_has_operations_by_name() {
        let source = "fn play(&self); fn seek_to(&self, at: f64); fn scale(&self, x: f64, y: f64);";
        let expanded = view(source, true).unwrap();
        let operations = quote!(operations: &[
            (4u32, "play", ::whisker::ElementValueKind::Null),
            (5u32, "seek-to", ::whisker::ElementValueKind::Float),
            (6u32, "scale", ::whisker::ElementValueKind::Array)
        ]);
        assert!(expanded.contains(&operations.to_string()), "{expanded}");
        assert!(!view(source, false).unwrap().contains("CppMembers"));
    }

    #[test]
    fn only_the_platform_of_the_host_class_refuses_children() {
        let refused = |has_cpp_view, hosts: &[RustHost]| {
            let source = "trait VideoSpec { fn play(&self); }";
            let item: ItemTrait = syn::parse_str(source).unwrap();
            let methods = contract::parse_methods(parse_quote!(Video), &item).unwrap();
            let expanded = view_methods(&methods, item, hosts, has_cpp_view).unwrap();
            expanded.to_string().replace(' ', "")
        };
        let check = |condition: &str, place: &str| {
            format!(
                "#[cfg({condition})]const_:()=::std::assert!(\
                 !<Videoas::whisker::__view::View>::HAS_CHILDREN,\
                 \"`Video`has`children`,whichaView{place}cannothaveyet\");"
            )
        };
        assert!(!refused(false, &[]).contains("HAS_CHILDREN"));
        let cpp = refused(true, &[]);
        assert!(
            cpp.contains(&check("target_os=\"windows\"", "inC++")),
            "{cpp}"
        );
        let host = RustHost {
            platform: "linux".into(),
            condition: quote!(target_os = "linux"),
            module: parse_quote!(linux),
        };
        let rust = refused(false, &[host]);
        assert!(
            rust.contains(&check("target_os=\"linux\"", "writteninRust")),
            "{rust}"
        );
    }

    #[test]
    fn a_view_in_cpp_cannot_have_an_async_operation() {
        let source = "async fn capture(&self) -> Result<String, ModuleError>;";
        assert!(view(source, false).is_ok());
        let error = view(source, true).unwrap_err().to_string();
        assert!(
            error.contains("cannot have an `async` operation"),
            "{error}"
        );
    }
}
