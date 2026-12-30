//! Libraries that are used when the system has them, and are looked for when they are first needed.

/// Makes `Api`, which holds functions of C libraries. `Api::open` gives nothing when a library or a function is missing.
macro_rules! library {
    ($($file:literal { $($name:ident: fn($($arg:ty),* $(,)?) $(-> $out:ty)?;)* })*) => {
        #[allow(clippy::type_complexity, non_snake_case)]
        struct Api { $($($name: unsafe extern "C" fn($($arg),*) $(-> $out)?,)*)* }

        impl Api {
            fn open() -> Option<Api> {
                use std::ffi::{c_char, c_int, c_void};
                unsafe extern "C" {
                    fn dlopen(name: *const c_char, how: c_int) -> *mut c_void;
                    fn dlsym(library: *mut c_void, name: *const c_char) -> *mut c_void;
                }
                const NOW: c_int = 2;
                // SAFETY: the names end with a zero, and the types are those of the libraries' headers.
                unsafe {
                    let mut out = std::mem::MaybeUninit::<Api>::uninit();
                    $(
                        let library = dlopen(concat!($file, "\0").as_ptr().cast(), NOW);
                        if library.is_null() {
                            return None;
                        }
                        $(
                            let found = dlsym(library, concat!(stringify!($name), "\0").as_ptr().cast());
                            if found.is_null() {
                                return None;
                            }
                            (&raw mut (*out.as_mut_ptr()).$name)
                                .write(std::mem::transmute::<*mut c_void, unsafe extern "C" fn($($arg),*) $(-> $out)?>(found));
                        )*
                    )*
                    Some(out.assume_init())
                }
            }
        }
    };
}
pub(crate) use library;
