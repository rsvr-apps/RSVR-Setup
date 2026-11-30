# vendor

`wgpu-hal/`: wgpu-hal 0.19.5 from crates.io (MIT OR Apache-2.0, its
licences inside), with one change in `src/dx12/suballocation.rs`: D3D12
memory blocks of 32 MB device / 16 MB upload instead of gpu-allocator's
256 MB / 64 MB defaults, which reserved ~320 MB of VRAM per device for a
dashboard tab that draws a few MB. Remove when moving to wgpu 22+
(`MemoryHints`).
