//! A `MultiArrayList` stores a list of a struct.
//!
//! **Experimental**: Only a small subset of a the array list API is implemented.
//!
//! ---
//!
//! > Instead of storing a single list of items, `MultiArrayList` stores separate lists for each field of the struct.
//! > This allows for memory savings if the struct has padding,
//! > and also improves cache usage if only some fields are needed for a computation.
//!
//! The primary API for accessing fields is the [`items(name)`][`MultiArrayList::items()`] function.
//!
//! ---
//! _inspired by [Zig's `MultiArrayList`](https://ziglang.org/documentation/master/std/#std.MultiArrayList)._
//!
//! # Example
//! ```rust
//! # use multi_array_list::MultiArrayList;
//! # use facet::Facet;
//! #[derive(Facet, Clone)]
//! struct Pizza {
//!     radius: u32,
//!     toppings: Vec<Topping>,
//! }
//!
//! #[derive(Facet, Clone, Copy)]
//! #[repr(u8)]
//! enum Topping {
//!     Tomato,
//!     Mozzarella,
//!     Anchovies,
//! }
//!
//! let mut order = MultiArrayList::<Pizza>::new();
//!
//! let margherita = Pizza {
//!     radius: 12,
//!     toppings: vec![Topping::Tomato],
//! };
//! order.push(margherita);
//!
//! let napoli = Pizza {
//!     radius: 12,
//!     toppings: vec![Topping::Tomato, Topping::Anchovies],
//! };
//! order.push(napoli);
//!
//! for topping in order.items_mut::<Vec<Topping>>("toppings") {
//!     topping.push(Topping::Mozzarella);
//! }
//! ```
#![warn(missing_docs)]

use std::alloc::{self, Layout};
use std::marker::PhantomData;
use std::mem::{self, ManuallyDrop};
use std::ptr;
use std::slice;

use facet::{Def, Facet, Field, PtrConst, ShapeLayout};
use facet_reflect::{Peek, Wip};

macro_rules! sized_layout {
    ($name:expr) => {{
        let ShapeLayout::Sized(field_layout) = $name.layout else {
            panic!("Can't handle unsized fields")
        };
        field_layout
    }};
}

/// A `MultiArrayList` stores a list of a struct.
///
/// > Instead of storing a single list of items, `MultiArrayList` stores separate lists for each field of the struct.
/// > This allows for memory savings if the struct has padding,
/// > and also improves cache usage if only some fields are needed for a computation.
///
/// The primary API for accessing fields is the [`items(name)`][`MultiArrayList::items()`] function.
#[derive(Debug)]
pub struct MultiArrayList<T>
where
    T: Facet<'static>,
{
    elems: *mut *mut u8,
    cap: usize,
    len: usize,

    _t: PhantomData<T>,
}

impl<T> MultiArrayList<T>
where
    T: Facet<'static>,
{
    /// Constructs a new, empty `MultiArrayList<T>`.
    ///
    /// # Examples
    ///
    /// ```rust
    /// # use multi_array_list::MultiArrayList;
    /// # use facet::Facet;
    /// #[derive(Facet)]
    /// struct Point {
    ///     x: i32,
    ///     y: i32
    /// }
    /// let mut list: MultiArrayList<Point> = MultiArrayList::new();
    /// ```
    pub fn new() -> MultiArrayList<T> {
        let fields = Self::fields();

        for field in fields {
            _ = sized_layout!(field.shape());
        }

        // SAFETY:
        // * We create the layout
        // * We alloc that
        unsafe {
            let elemn = fields.len();
            let layout = Layout::array::<*mut u8>(elemn).unwrap();
            let elems = alloc::alloc(layout) as *mut *mut u8;

            MultiArrayList {
                elems,
                cap: 0,
                len: 0,
                _t: PhantomData,
            }
        }
    }

    fn elem_ptrs(&self) -> &[*const u8] {
        unsafe { slice::from_raw_parts(self.elems as *const *const u8, Self::fields().len()) }
    }

    fn elem_ptrs_mut(&self) -> &[*mut u8] {
        unsafe { slice::from_raw_parts(self.elems as *const *mut u8, Self::fields().len()) }
    }

    fn fields() -> &'static [Field] {
        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("MultiArrayList only works for structs");
        };

        sdef.fields
    }

    /// Returns the total number of elements the vector can hold without reallocating.
    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Returns the number of elements in the `MultiArrayList`, also referred to as its ‘length’.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Appends an element to the back of a collection.
    pub fn push(&mut self, value: T) {
        let len = self.len;

        // We will consume this value, don't drop it.
        let value = ManuallyDrop::new(value);

        if len == self.capacity() {
            self.grow_one();
        }

        unsafe {
            let value = Peek::new(&*value);
            let value_ptr = value.data().as_byte_ptr();

            let elem_ptrs = self.elem_ptrs_mut();

            for (field, elem) in Self::fields().iter().zip(elem_ptrs) {
                let field_layout = sized_layout!(field.shape());

                let offset = field.offset;
                let size = field_layout.size();

                let field_elem = elem.offset((size * self.len()) as isize);
                let src = value_ptr.offset(offset as isize);
                ptr::copy_nonoverlapping(src, field_elem, size);
            }
        }

        self.len += 1;
    }

    /// Removes the last element from the `MultiArrayList` and returns it, or `None` if it is empty.
    pub fn pop(&mut self) -> Option<T> {
        if self.len() == 0 {
            return None;
        }
        let idx = self.len() - 1;
        let mut wip = Wip::alloc::<T>().unwrap();

        unsafe {
            let elem_ptrs = self.elem_ptrs_mut();

            for (field, elem) in Self::fields().iter().zip(elem_ptrs) {
                let shape = field.shape();
                let field_layout = sized_layout!(field.shape());

                let size = field_layout.size();
                let field_elem = elem.offset((size * idx) as isize);
                let ptr = PtrConst::new(field_elem);
                wip = wip.put_shape(ptr, shape).unwrap();
            }
        }

        let v = wip.build().unwrap();
        let v = v.materialize().unwrap();
        self.len -= 1;
        Some(v)
    }

    /// Returns an iterator over the `MultiArrayList`.
    ///
    /// The iterator yields all items from start to end.
    pub fn iter<'a>(&'a self) -> Iter<'a, T> {
        Iter {
            array: self,
            pos: 0,
        }
    }

    /// Get an iterator of values for a specified field.
    ///
    /// # Panics
    ///
    /// * Panics if the requested field does not exit.
    /// * Panics if the requested type does not match the found field.
    pub fn items<'a, V>(&'a self, name: &'static str) -> Slice<'a, V>
    where
        V: Facet<'static>,
    {
        let fields = Self::fields();
        let elem_ptrs = self.elem_ptrs();
        for (idx, field) in fields.iter().enumerate() {
            if field.name == name {
                let typeid = field.shape().id;
                assert_eq!(V::SHAPE.id, typeid, "wrong type requested");

                let field_layout = sized_layout!(field.shape());
                let elem_size = field_layout.size();

                unsafe {
                    let ptr = elem_ptrs[idx];
                    let end = ptr.offset((self.len * elem_size) as isize);

                    return Slice {
                        ptr,
                        end,
                        typ: PhantomData,
                    };
                }
            }
        }

        panic!("unknown item name");
    }

    /// Get an iterator of mutable values for a specified field.
    ///
    /// # Panics
    ///
    /// * Panics if the requested field does not exit.
    /// * Panics if the requested type does not match the found field.
    pub fn items_mut<'a, V>(&'a mut self, name: &'static str) -> SliceMut<'a, V>
    where
        V: Facet<'static>,
    {
        let fields = Self::fields();
        let elem_ptrs = self.elem_ptrs_mut();
        for (idx, field) in fields.iter().enumerate() {
            if field.name == name {
                let typeid = field.shape().id;
                assert_eq!(V::SHAPE.id, typeid, "wrong type requested");

                let field_layout = sized_layout!(field.shape());
                let elem_size = field_layout.size();

                unsafe {
                    let ptr = elem_ptrs[idx];
                    let end = ptr.offset((self.len * elem_size) as isize);

                    return SliceMut {
                        ptr,
                        end,
                        typ: PhantomData,
                    };
                }
            }
        }

        panic!("unknown item name");
    }

    fn grow_one(&mut self) {
        let old_cap = self.capacity();
        let new_cap = old_cap + 1;

        let fields = Self::fields();

        for (idx, field) in fields.iter().enumerate() {
            let field_layout = sized_layout!(field.shape());

            let element_size = field_layout.size();
            let align = field_layout.align();
            let old_array_size = element_size * old_cap;
            let new_array_size = element_size * new_cap;

            unsafe {
                let ptr = self.elems.offset(idx as isize);
                if old_cap == 0 {
                    let layout = Layout::from_size_align_unchecked(new_array_size, align);
                    *ptr = alloc::alloc(layout);
                } else {
                    let layout = Layout::from_size_align_unchecked(old_array_size, align);
                    *ptr = alloc::realloc(*ptr, layout, new_array_size);
                }
            }
        }

        self.cap = new_cap;
    }

    /// Shrinks the capacity of the vector as much as possible.
    pub fn shrink_to_fit(&mut self) {
        let cur_cap = self.capacity();
        let len = self.len();
        if len == cur_cap {
            return;
        }

        unsafe {
            for (idx, field) in Self::fields().iter().enumerate() {
                let field_layout = sized_layout!(field.shape());

                let element_size = field_layout.size();
                let align = field_layout.align();
                let old_array_size = element_size * cur_cap;
                let new_array_size = element_size * len;

                let ptr = self.elems.offset(idx as isize);
                let layout = Layout::from_size_align_unchecked(old_array_size, align);
                if new_array_size == 0 {
                    alloc::dealloc(*ptr, layout);
                    *ptr = ptr::null_mut();
                } else {
                    *ptr = alloc::realloc(*ptr, layout, new_array_size);
                }
            }
        }

        self.cap = len;
    }
}

impl<T> Drop for MultiArrayList<T>
where
    T: Facet<'static>,
{
    fn drop(&mut self) {
        while let Some(elem) = self.pop() {
            drop(elem);
        }

        let fields = Self::fields();

        unsafe {
            self.shrink_to_fit();

            let elemn = fields.len();
            let layout = Layout::array::<*mut u8>(elemn).unwrap();
            alloc::dealloc(self.elems as *mut u8, layout);
        }
    }
}

/// An iterator over all values of a specified field.
pub struct Slice<'a, V> {
    ptr: *const u8,
    end: *const u8,
    typ: PhantomData<&'a V>,
}

impl<'a, V> Iterator for Slice<'a, V>
where
    V: Facet<'static>,
{
    type Item = &'a V;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ptr >= self.end {
            return None;
        }
        let layout = sized_layout!(V::SHAPE);
        let elem_size = layout.size();

        unsafe {
            let slice: &[u8] = slice::from_raw_parts(self.ptr, elem_size);
            let val = mem::transmute_copy::<&[u8], &V>(&slice);
            self.ptr = self.ptr.offset(elem_size as isize);
            return Some(val);
        }
    }
}

/// An iterator over mutable values of a specified field.
pub struct SliceMut<'a, V> {
    ptr: *mut u8,
    end: *mut u8,
    typ: PhantomData<&'a mut V>,
}

impl<'a, V> Iterator for SliceMut<'a, V>
where
    V: Facet<'static>,
{
    type Item = &'a mut V;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ptr >= self.end {
            return None;
        }
        let layout = sized_layout!(V::SHAPE);
        let elem_size = layout.size();

        unsafe {
            let mut slice: &mut [u8] = slice::from_raw_parts_mut(self.ptr, elem_size);
            let val = mem::transmute_copy::<&mut [u8], &mut V>(&mut slice);
            self.ptr = self.ptr.offset(elem_size as isize);
            return Some(val);
        }
    }
}

/// An iterator over all elements of the `MultiArrayList`.
pub struct Iter<'a, T>
where
    T: Facet<'static>,
{
    array: &'a MultiArrayList<T>,
    pos: usize,
}

impl<'a, T> Iterator for Iter<'a, T>
where
    T: Facet<'static>,
{
    type Item = IterRef<'a, T>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.array.len() {
            return None;
        }

        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("MultiArrayList only works for structs");
        };

        let fields = sdef.fields;
        unsafe {
            let elems_slice =
                slice::from_raw_parts(self.array.elems as *const *const u8, fields.len());

            self.pos += 1;
            Some(IterRef {
                ptr: elems_slice,
                idx: self.pos - 1,
                elem: PhantomData,
            })
        }
    }
}

/// A reference to a single element of `T`.
///
/// Use [`get(field)`][`IterRef::get`] to access a single field.
pub struct IterRef<'a, T>
where
    T: Facet<'static>,
{
    ptr: &'a [*const u8],
    idx: usize,
    elem: PhantomData<&'a T>,
}

impl<'a, T> IterRef<'a, T>
where
    T: Facet<'static>,
{
    /// Get a specified field of `T`.
    ///
    /// # Panics
    ///
    /// * Panics if the requested field does not exit.
    /// * Panics if the requested type does not match the found field.
    pub fn get<V>(&self, name: &'static str) -> &V
    where
        V: Facet<'static>,
    {
        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("MultiArrayList only works for structs");
        };
        let fields = sdef.fields;
        for (field_idx, field) in fields.iter().enumerate() {
            if field.name == name {
                let typeid = field.shape().id;
                assert_eq!(V::SHAPE.id, typeid, "wrong type requested");

                let field_layout = sized_layout!(field.shape());
                let elem_size = field_layout.size();

                unsafe {
                    let ptr = self.ptr[field_idx].offset((self.idx * elem_size) as isize);
                    let slice: &[u8] = slice::from_raw_parts(ptr, elem_size);
                    let val = mem::transmute_copy::<&[u8], &V>(&slice);
                    return val;
                }
            }
        }

        panic!("unknown item name {}", name);
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use std::mem;

    #[derive(Facet)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[derive(Facet)]
    #[repr(u8)]
    #[allow(dead_code)]
    enum Random {
        Four,
    }

    #[test]
    fn size() {
        assert_eq!(24, mem::size_of::<MultiArrayList<Point>>());
    }

    #[test]
    fn empty() {
        let list = MultiArrayList::<Point>::new();
        assert_eq!(0, list.len());
        assert_eq!(0, list.capacity());
    }

    #[test]
    #[should_panic = "structs"]
    fn struct_only() {
        let _m = MultiArrayList::<Random>::new();
    }

    #[test]
    #[should_panic = "structs"]
    fn not_empty() {
        let _m = MultiArrayList::<()>::new();
    }
}
