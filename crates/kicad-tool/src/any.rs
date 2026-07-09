//! `AnyValue` — the Rust port of KiCad's `ki::any` type-erased parameter box.
//!
//! C++ truth: `include/ki_any.h` (a `std::any`-like copyable container) is used
//! as the generic parameter carried by both `TOOL_ACTION` (`m_param`) and
//! `TOOL_EVENT` (`m_param`).  In C++ the value is retrieved by value with a
//! typed `any_cast<T>()`; a bad cast asserts.  We mirror this with a cloneable
//! type-erased box and a fallible typed accessor (`get::<T>()`), which returns
//! `None` instead of asserting (library code never panics on a type mismatch).

use std::any::Any;
use std::rc::Rc;

/// Type-erased, cheaply-cloneable parameter container (`ki::any`).
///
/// Values are stored behind an `Rc<dyn Any>`, so cloning an `AnyValue` shares
/// the underlying value (KiCad's `ki::any` is copyable; parameters are treated
/// as immutable once set, so sharing is equivalent for our purposes).
#[derive(Clone, Default)]
pub struct AnyValue {
    inner: Option<Rc<dyn Any>>,
}

impl AnyValue {
    /// An empty value (`ki::any` default-constructed / `has_value() == false`).
    pub fn empty() -> Self {
        AnyValue { inner: None }
    }

    /// Wrap a concrete value (`ki::any( v )`).
    pub fn new<T: Any + 'static>(value: T) -> Self {
        AnyValue { inner: Some(Rc::new(value)) }
    }

    /// `has_value()`.
    pub fn has_value(&self) -> bool {
        self.inner.is_some()
    }

    /// True if the stored value is of type `T`.
    pub fn is<T: Any + 'static>(&self) -> bool {
        matches!(&self.inner, Some(rc) if rc.is::<T>())
    }

    /// Typed accessor (`any_cast<T>()`), returning a clone of the stored value.
    ///
    /// Returns `None` if there is no value or the type does not match (the C++
    /// code asserts on a bad cast; we never panic in library code).
    pub fn get<T: Any + Clone + 'static>(&self) -> Option<T> {
        self.inner.as_ref()?.downcast_ref::<T>().cloned()
    }

    /// `type().name()` — the `TypeId`-backed type name, if any.
    pub fn type_name(&self) -> Option<&'static str> {
        self.inner.as_ref().map(|rc| type_name_of(rc.as_ref()))
    }
}

fn type_name_of<T: Any + ?Sized>(_v: &T) -> &'static str {
    std::any::type_name::<T>()
}

impl std::fmt::Debug for AnyValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnyValue")
            .field("has_value", &self.has_value())
            .finish()
    }
}
