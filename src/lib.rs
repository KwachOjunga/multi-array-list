use std::alloc::{self, Layout};
use std::marker::PhantomData;
use std::mem::ManuallyDrop;
use std::ptr;
use std::slice;

use facet::{Def, Facet, PtrConst, ShapeLayout};
use facet_reflect::{Peek, Wip};

#[derive(Debug)]
pub struct MultiArray<T>
where
    T: Facet<'static>,
{
    elems: *mut *mut u8,
    cap: usize,
    len: usize,

    _t: PhantomData<T>,
}

impl<T> MultiArray<T>
where
    T: Facet<'static>,
{
    pub fn new() -> MultiArray<T> {
        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("MultiArray only works for structs");
        };

        for field in sdef.fields {
            let ShapeLayout::Sized(_) = field.shape().layout else {
                panic!("sized field required");
            };
        }

        // SAFETY:
        // * We create the layout
        // * We alloc that
        unsafe {
            let elemn = sdef.fields.len();
            let layout = Layout::array::<*mut u8>(elemn).unwrap();
            let elems = alloc::alloc(layout) as *mut *mut u8;

            MultiArray {
                elems,
                cap: 0,
                len: 0,
                _t: PhantomData,
            }
        }
    }

    pub fn capacity(&self) -> usize {
        self.cap
    }

    pub fn len(&self) -> usize {
        self.len
    }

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

            let Def::Struct(sdef) = T::SHAPE.def else {
                panic!("can't handle non-struct")
            };
            let elems_slice = slice::from_raw_parts_mut(self.elems, sdef.fields.len());

            for (idx, field) in sdef.fields.iter().enumerate() {
                let ShapeLayout::Sized(field_layout) = field.shape().layout else {
                    panic!("sized field required");
                };

                let offset = field.offset;
                let size = field_layout.size();

                let field_elem = elems_slice[idx].offset((size * self.len()) as isize);
                let src = value_ptr.offset(offset as isize);
                ptr::copy_nonoverlapping(src, field_elem, size);
            }
        }

        self.len += 1;
    }

    pub fn pop(&mut self) -> Option<T> {
        if self.len() == 0 {
            return None;
        }
        let idx = self.len() - 1;
        let mut wip = Wip::alloc::<T>().unwrap();

        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("can't handle non-struct")
        };

        unsafe {
            let elems_slice = slice::from_raw_parts(self.elems, sdef.fields.len());

            for (field, elem) in sdef.fields.iter().zip(elems_slice) {
                let shape = field.shape();
                let ShapeLayout::Sized(field_layout) = shape.layout else {
                    panic!("Can't handle unsized fields")
                };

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

    fn grow_one(&mut self) {
        let old_cap = self.capacity();
        let new_cap = old_cap + 1;

        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("can't handle non-struct")
        };

        for (idx, field) in sdef.fields.iter().enumerate() {
            let shape = field.shape();
            let ShapeLayout::Sized(field_layout) = shape.layout else {
                panic!("Can't handle unsized fields")
            };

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

    pub fn shrink_to_fit(&mut self) {
        let cur_cap = self.capacity();
        let len = self.len();
        if len == cur_cap {
            return;
        }

        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("can't handle non-struct")
        };

        unsafe {
            for (idx, field) in sdef.fields.iter().enumerate() {
                let shape = field.shape();
                let ShapeLayout::Sized(field_layout) = shape.layout else {
                    panic!("Can't handle unsized fields")
                };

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

impl<T> Drop for MultiArray<T>
where
    T: Facet<'static>,
{
    fn drop(&mut self) {
        while let Some(elem) = self.pop() {
            drop(elem);
        }

        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("MultiArray only works for structs");
        };

        unsafe {
            self.shrink_to_fit();

            let elemn = sdef.fields.len();
            let layout = Layout::array::<*mut u8>(elemn).unwrap();
            alloc::dealloc(self.elems as *mut u8, layout);
        }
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
        assert_eq!(24, mem::size_of::<MultiArray<Point>>());
    }

    #[test]
    fn empty() {
        let list = MultiArray::<Point>::new();
        assert_eq!(0, list.len());
        assert_eq!(0, list.capacity());
    }

    #[test]
    #[should_panic = "structs"]
    fn struct_only() {
        let _m = MultiArray::<Random>::new();
    }

    #[test]
    #[should_panic = "structs"]
    fn not_empty() {
        let _m = MultiArray::<()>::new();
    }
}
