//! Types of the game, as `bs_cordl` declares them.

use qmerge_rs::libil2cpp::{self, Il2CppObject, Type};
use std::marker::PhantomData;

macro_rules! object {
    ($name:ident $(<$t:ident>)? => $namespace:literal . $class:literal) => {
        #[repr(C)]
        pub struct $name $(<$t: Type>)? {
            object: Il2CppObject,
            $(marker: PhantomData<$t>,)?
        }
        libil2cpp::unsafe_impl_reference_type!(
            in libil2cpp for $name$(<$t>)?.object => $namespace.$class$(<$t>)?
        );
    };
}

object!(Object => "System"."Object");
object!(IDisposable => "System"."IDisposable");
object!(IComparable_1<T> => "System"."IComparable`1");
object!(List_1<T> => "System.Collections.Generic"."List`1");

// What cordl generates with its feature `traits`

pub trait Object_Methods {
    fn GetHashCode(&self) -> i32;
}

pub trait IDisposable_Methods {
    fn Dispose(&self);
}

pub trait IComparable_1_Methods<T> {
    fn CompareTo(&self, other: T) -> i32;
}
