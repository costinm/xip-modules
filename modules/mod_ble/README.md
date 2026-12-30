# mod_ble

BLE companion policy over native NimBLE mechanisms (`xip_nimble` in `include/xip.h` / `crates/xip-abi/src/nimble.rs`, implemented by `components/xip_ble`). Wire contract: [proto/ble.proto](../../proto/ble.proto).

## Runtime Notes

- Hosts the `ble` component (`104`, manifest key `11`) and owns service UUIDs, advertisement intervals, device name, default PSM `0x0080`, scan filter, and CoC pool sizing.
- Other modules reach the hosted vtable via `get_component("ble")` (`xip_ble` in `include/xip.h`).
- Security defaults are stack-configured (bonding, LE Secure Connections, no MITM, security level 2, dual-side key distribution); the CoC channel is plaintext until the peer bonds.
- Persistent `ble.boot` NVS setting controls auto-start (with `XIP_BLE_RELEASE_WHEN_OFF`, booting with `ble.boot` off releases controller RAM until reboot with it on); when enabled, `mod_ble` starts advertising 5 s after module start.
- Scan cache size is bounded by `min(16, CONFIG_XIP_BLE_SCAN_CACHE)`.
