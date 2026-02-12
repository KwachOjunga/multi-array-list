use std::alloc;

use cap::Cap;
use multi_array_list::MultiArrayList;

#[global_allocator]
static ALLOCATOR: Cap<alloc::System> = Cap::new(alloc::System, usize::max_value());

#[derive(Clone, PartialEq, Eq, Debug)]
struct Pizza {
    radius: i32,
    toppings: Vec<Topping>,
}

#[derive(Clone, PartialEq, Eq, Debug)]
#[repr(u8)]
#[allow(dead_code)]
enum Topping {
    Tomato,
    Mozzarella,
    Anchovies,
}

fn main() {
    const N: usize = 500;

    let alloc_start = ALLOCATOR.allocated();
    println!("Currently allocated: {alloc_start}B");

    let _vec: Vec<_> = (0..N)
        .map(|i| Pizza {
            radius: i as i32,
            toppings: vec![],
        })
        .collect();

    let alloc_after_vec = ALLOCATOR.allocated();
    println!("Vec allocated:  {}B", alloc_after_vec - alloc_start);

    let mut list = MultiArrayList::<Pizza>::new();
    for i in 0..N {
        list.push(Pizza {
            radius: i as i32,
            toppings: vec![],
        });
    }

    let alloc_after_list = ALLOCATOR.allocated();
    println!("List allocated: {}B", alloc_after_list - alloc_after_vec);
}
