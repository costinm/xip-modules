//! The behaviour of wasm modules is tested through the host runtime (`crates/xip-runtime-host/tests`, which load `mod_rtest`,
//! `mod_system` (with its sys component) and `mod_ble` as wasm). Here: what needs no runtime.
use xip_wasm::WasmSpace;

#[test]
fn rejects_garbage() {
    let space = WasmSpace::new(1 << 20).unwrap();
    assert!(space.load(1, b"not wasm").is_err());
}

#[test]
fn regions_are_inside_the_memory_and_distinct() {
    let space = WasmSpace::new(1 << 20).unwrap();
    let (a, b) = (space.region(100).unwrap(), space.region(100).unwrap());
    assert!(space.contains(a.ptr) && space.contains(b.ptr));
    assert_ne!(a.addr, b.addr);
    assert!(space.region(1 << 30).is_err());
}

#[test]
fn pic_module_loads_into_multiple_slots_with_independent_relocs() {
    let wat = r#"
      (module
        (import "env" "memory" (memory 1))
        (import "env" "__indirect_function_table" (table 1 funcref))
        (import "env" "__stack_pointer" (global $sp (mut i32)))
        (import "env" "__memory_base" (global $mb i32))
        (import "env" "__table_base" (global $tb i32))
        (func $cb (param i32 i32) (result i32)
          local.get 0
          local.get 1
          i32.add)
        (elem (global.get $tb) func $cb)
        ;; 0: counter, 4: relocated data pointer, 8: relocated table index, 12: magic (42)
        (data (global.get $mb) "\00\00\00\00\00\00\00\00\00\00\00\00\2a\00\00\00")
        (func (export "__wasm_apply_data_relocs")
          global.get $mb
          i32.const 4
          i32.add
          global.get $mb
          i32.const 12
          i32.add
          i32.store
          global.get $mb
          i32.const 8
          i32.add
          global.get $tb
          i32.store)
        (func (export "xip_handle") (param i32 i32 i32) (result i32)
          (if (local.get 1)
            (then
              (i32.store (local.get 1) (i32.load (i32.add (global.get $mb) (i32.const 4))))
              (i32.store offset=4 (local.get 1) (i32.load (i32.add (global.get $mb) (i32.const 8))))))
          (i32.store (global.get $mb) (i32.add (i32.load (global.get $mb)) (i32.const 1)))
          (i32.add
            (i32.load (i32.load (i32.add (global.get $mb) (i32.const 4))))
            (i32.add
              (i32.load (global.get $mb))
              (i32.gt_u (global.get $sp) (global.get $mb))))))
    "#;
    let bytes = wat::parse_str(wat).unwrap();
    let space = WasmSpace::new(1 << 20).unwrap();
    space.load(1, &bytes).unwrap();
    space.load(2, &bytes).unwrap();
    let mut host: xip_abi::Host = unsafe { core::mem::zeroed() };
    host.abi_version = xip_abi::ABI_VERSION;
    host.size = core::mem::size_of::<xip_abi::Host>() as u32;
    let call = xip_abi::Call {
        size: core::mem::size_of::<xip_abi::Call>() as u32,
        ..unsafe { core::mem::zeroed() }
    };
    let s1 = space.region(16).unwrap();
    let s2 = space.region(16).unwrap();
    assert_eq!(space.invoke(1, &host, s1.ptr, &call).unwrap(), 42 + 1 + 1);
    assert_eq!(space.invoke(1, &host, s1.ptr, &call).unwrap(), 42 + 2 + 1);
    assert_eq!(space.invoke(2, &host, s2.ptr, &call).unwrap(), 42 + 1 + 1);
    let r1 = unsafe { core::slice::from_raw_parts(s1.ptr as *const u8, 8) };
    let r2 = unsafe { core::slice::from_raw_parts(s2.ptr as *const u8, 8) };
    let p1 = u32::from_le_bytes(r1[0..4].try_into().unwrap()) as usize;
    let p2 = u32::from_le_bytes(r2[0..4].try_into().unwrap()) as usize;
    let t1 = u32::from_le_bytes(r1[4..8].try_into().unwrap());
    let t2 = u32::from_le_bytes(r2[4..8].try_into().unwrap());
    assert_eq!(p1, xip_wasm::slot_base(1) + 12);
    assert_eq!(p2, xip_wasm::slot_base(2) + 12);
    assert_eq!((t1, t2), (1, 1));
    assert_eq!(space.call_table(1, &host, t1, 10, &[xip_wasm::TableArg::Val(7)]).unwrap(), 17);
    assert_eq!(space.call_table(2, &host, t2, 20, &[xip_wasm::TableArg::Val(5)]).unwrap(), 25);
}
