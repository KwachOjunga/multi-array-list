#![allow(unsafe_op_in_unsafe_fn)]

use std::alloc::{self, Layout};
use std::marker::PhantomData;
use std::ptr;
use std::slice;

use facet::{Def, Facet, PtrConst, ShapeLayout};
use facet_pretty::FacetPretty;
use facet_reflect::{Peek, Wip};

#[derive(Facet, Debug)]
struct Monster {
    anim: Animation,
    kind: Kind,
}

#[derive(Facet, Debug)]
struct Animation {
    x: f32,
    y: f32,
}

#[derive(Facet, Debug)]
#[repr(u8)]
#[allow(dead_code)]
enum Kind {
    Snake,
    Bat,
    Wolf,
    Dingo,
    Human,
}

#[derive(Facet, Debug)]
struct Point {
    x: i32,
    y: i32,
}

#[derive(Debug)]
struct MultiArray<T>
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
    fn new() -> MultiArray<T> {
        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("MultiArray only works for structs");
        };

        // TODO:
        // * Check all non-ZST fields
        // * Check all sized fields

        // SAFETY:
        // * We create the layout
        // * We alloc that
        unsafe {
            let elemn = sdef.fields.len();
            let layout = Layout::array::<*mut u8>(elemn).unwrap();
            dbg!("new layout", layout);
            let elems = alloc::alloc(layout) as *mut *mut u8;

            MultiArray {
                elems,
                cap: 0,
                len: 0,
                _t: PhantomData,
            }
        }
    }

    fn capacity(&self) -> usize {
        self.cap
    }

    fn len(&self) -> usize {
        self.len
    }

    fn push(&mut self, value: T) {
        let len = self.len;

        if len == self.capacity() {
            unsafe { self.grow_one() }
        }

        unsafe {
            let value = Peek::new(&value);
            let value_ptr = value.data().as_byte_ptr();

            let Def::Struct(sdef) = T::SHAPE.def else {
                panic!("can't handle non-struct")
            };
            let elems_slice = slice::from_raw_parts_mut(self.elems, sdef.fields.len());

            for (idx, field) in sdef.fields.iter().enumerate() {
                let ShapeLayout::Sized(field_layout) = field.shape().layout else {
                    panic!("sized field requied");
                };
                let offset = field.offset;
                let size = field_layout.size();
                dbg!(offset, size);

                let field_elem = elems_slice[idx].offset((size * self.len()) as isize);
                let src = value_ptr.offset(offset as isize);
                ptr::copy_nonoverlapping(src, field_elem, size);
            }
        }

        self.len += 1;
    }

    fn pop(&mut self) -> Option<T> {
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

    unsafe fn grow_one(&mut self) {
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

            let ptr = self.elems.offset(idx as isize);
            if old_cap == 0 {
                let layout = Layout::from_size_align_unchecked(new_array_size, align);
                *ptr = alloc::alloc(layout);
            } else {
                let layout = Layout::from_size_align_unchecked(old_array_size, align);
                *ptr = alloc::realloc(*ptr, layout, new_array_size);
            }
        }

        self.cap = new_cap;
    }

    unsafe fn shrink_to_fit(&mut self) {
        let cur_cap = self.capacity();
        let len = self.len();
        if len == cur_cap {
            return;
        }

        let Def::Struct(sdef) = T::SHAPE.def else {
            panic!("can't handle non-struct")
        };

        let to_delete = cur_cap - len;
        dbg!(to_delete);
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

        self.cap = len;
    }
}

impl<T> Drop for MultiArray<T>
where
    T: Facet<'static>,
{
    fn drop(&mut self) {
        while let Some(_elem) = self.pop() {}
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

fn main() {
    let point = Point { x: 47, y: 23 };
    println!("{}", point.pretty());

    let mut points = MultiArray::<Point>::new();
    points.push(point);

    println!("{:?}", points);

    let point = points.pop();
    println!("{} | {:?}", point.pretty(), points);

    let point = points.pop();
    println!("{} | {:?}", point.pretty(), points);

    let mut monsters = MultiArray::<Monster>::new();

    let m = Monster {
        anim: Animation { x: 3.1, y: 2.0 },
        kind: Kind::Wolf,
    };
    monsters.push(m);

    let m = Monster {
        anim: Animation { x: 17.0, y: 98.0 },
        kind: Kind::Wolf,
    };
    monsters.push(m);

    let m = monsters.pop();
    println!("{} | {:?}", m.pretty(), monsters);
}
